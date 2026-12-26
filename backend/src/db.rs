use crate::models::*;
use crate::ticket_prefix::{generate_ticket_prefix, normalize_ticket_prefix, validate_ticket_prefix};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectWriteError {
    Invalid(String),
    Conflict(String),
    Db(String),
}

impl fmt::Display for ProjectWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::Conflict(msg) | Self::Db(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ProjectWriteError {}

impl From<ProjectWriteError> for String {
    fn from(err: ProjectWriteError) -> Self {
        err.to_string()
    }
}

fn is_unique_constraint_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn preview_from_content(content: &str, attachments: &[Attachment]) -> String {
    let trimmed: String = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = if !trimmed.is_empty() {
        trimmed
    } else if !attachments.is_empty() {
        let names: Vec<&str> = attachments.iter().map(|a| a.original_name.as_str()).collect();
        format!("[Attached: {}]", names.join(", "))
    } else {
        String::new()
    };
    let chars: Vec<char> = base.chars().collect();
    if chars.len() <= 120 {
        base
    } else {
        let mut s: String = chars[..119].iter().collect();
        s.push('…');
        s
    }
}

fn normalize_string_list(items: Vec<String>, uppercase: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in items {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val = if uppercase {
            trimmed.to_ascii_uppercase()
        } else {
            trimmed.to_string()
        };
        if !out.iter().any(|existing| existing == &val) {
            out.push(val);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedAcpSession {
    pub chat_id: String,
    pub agent_id: String,
    pub cwd: String,
    pub session_id: String,
    pub sent_message_ids: Vec<String>,
    pub model: String,
    pub last_context_size: Option<u64>,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    pub attachments_dir: PathBuf,
    pub worktrees_dir: PathBuf,
    pub artifact_media_dir: PathBuf,
}

impl Database {
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create data dir: {e}"))?;
        let attachments_dir = data_dir.join("attachments");
        fs::create_dir_all(&attachments_dir)
            .map_err(|e| format!("create attachments dir: {e}"))?;
        let worktrees_dir = data_dir.join("worktrees");
        fs::create_dir_all(&worktrees_dir)
            .map_err(|e| format!("create worktrees dir: {e}"))?;
        let artifact_media_dir = data_dir.join("artifact-media");
        fs::create_dir_all(&artifact_media_dir)
            .map_err(|e| format!("create artifact media dir: {e}"))?;
        let db_path = data_dir.join("clankers.db");
        let conn = Connection::open(&db_path).map_err(|e| format!("open db: {e}"))?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            attachments_dir,
            worktrees_dir,
            artifact_media_dir,
        };
        db.init_schema()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("open in-memory db: {e}"))?;
        let attachments_dir = std::env::temp_dir().join(format!("roger-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&attachments_dir)
            .map_err(|e| format!("create temp attachments dir: {e}"))?;
        let worktrees_dir =
            std::env::temp_dir().join(format!("roger-test-worktrees-{}", Uuid::new_v4()));
        fs::create_dir_all(&worktrees_dir)
            .map_err(|e| format!("create temp worktrees dir: {e}"))?;
        let artifact_media_dir =
            std::env::temp_dir().join(format!("roger-test-media-{}", Uuid::new_v4()));
        fs::create_dir_all(&artifact_media_dir)
            .map_err(|e| format!("create temp artifact media dir: {e}"))?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            attachments_dir,
            worktrees_dir,
            artifact_media_dir,
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT '#1884fc',
                ticket_prefix TEXT NOT NULL DEFAULT '',
                default_branch TEXT,
                default_use_worktree INTEGER NOT NULL DEFAULT 1,
                auto_push_on_merge INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                title_locked INTEGER NOT NULL DEFAULT 0,
                topic_divergence_json TEXT,
                dismissed_divergence_message_id TEXT,
                model TEXT NOT NULL DEFAULT 'sonnet-high',
                agent_id TEXT NOT NULL DEFAULT 'claude',
                project_id TEXT,
                branch TEXT,
                worktree_path TEXT,
                handoff_from_chat_id TEXT,
                parent_chat_id TEXT,
                quoted_text TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                is_orchestrator INTEGER NOT NULL DEFAULT 0,
                context_usage_json TEXT,
                created_by TEXT,
                inbox_state TEXT,
                inbox_badge TEXT,
                inbox_summary TEXT,
                inbox_draft_prompt TEXT,
                inbox_context_json TEXT,
                last_message_preview TEXT NOT NULL DEFAULT '',
                last_message_at TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS chat_messages (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                model TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                thoughts_json TEXT NOT NULL DEFAULT '[]',
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                plan_json TEXT NOT NULL DEFAULT '[]',
                context_items_json TEXT NOT NULL DEFAULT '[]',
                hidden INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS screenshots (
                id TEXT PRIMARY KEY,
                chat_id TEXT,
                page_url TEXT NOT NULL,
                title TEXT NOT NULL DEFAULT '',
                filename TEXT NOT NULL,
                path TEXT NOT NULL,
                url TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS approval_requests (
                id TEXT PRIMARY KEY,
                chat_id TEXT,
                source TEXT NOT NULL,
                action TEXT NOT NULL,
                summary TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                status TEXT NOT NULL,
                reason TEXT,
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );

            CREATE TABLE IF NOT EXISTS acp_sessions (
                chat_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                cwd TEXT NOT NULL,
                session_id TEXT NOT NULL,
                sent_message_ids_json TEXT NOT NULL DEFAULT '[]',
                model TEXT NOT NULL DEFAULT '',
                last_context_size INTEGER,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (chat_id, agent_id, cwd)
            );

            CREATE TABLE IF NOT EXISTS review_rankings (
                subject TEXT NOT NULL,
                ranking_key TEXT NOT NULL,
                ranking_json TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (subject, ranking_key)
            );

            DROP TABLE IF EXISTS doc_comments;
            DROP TABLE IF EXISTS change_guide_reviewed;
            DROP TABLE IF EXISTS claude_desktop_handoffs;

            CREATE INDEX IF NOT EXISTS idx_chat_messages_chat_created
                ON chat_messages(chat_id, created_at);

            CREATE INDEX IF NOT EXISTS idx_acp_sessions_chat
                ON acp_sessions(chat_id);

            CREATE TABLE IF NOT EXISTS project_repo_indexes (
                project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
                structural_hash TEXT NOT NULL,
                index_json TEXT NOT NULL,
                indexed_at TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("init schema: {e}"))?;

        Self::ensure_column(&conn, "projects", "default_branch", "TEXT")?;
        Self::ensure_column(
            &conn,
            "projects",
            "default_use_worktree",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        Self::migrate_projects_default_use_worktree_once(&conn)?;
        Self::ensure_column(
            &conn,
            "projects",
            "auto_push_on_merge",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        Self::ensure_column(
            &conn,
            "projects",
            "linear_team_keys_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "projects",
            "linear_project_ids_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "projects",
            "ticket_prefix",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        Self::migrate_projects_ticket_prefix(&conn)?;
        Self::ensure_column(
            &conn,
            "projects",
            "run_commands_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(&conn, "projects", "default_node_id", "TEXT")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS worker_nodes (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                tailscale_url TEXT NOT NULL UNIQUE,
                token_secret_key TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                auto_sync_configs INTEGER NOT NULL DEFAULT 1,
                routing_priority INTEGER NOT NULL DEFAULT 100,
                max_slots_override INTEGER,
                status TEXT NOT NULL DEFAULT 'offline',
                capabilities_json TEXT NOT NULL DEFAULT '{}',
                telemetry_json TEXT NOT NULL DEFAULT '{}',
                synced_config_hash TEXT,
                synced_config_at TEXT,
                last_seen_at TEXT,
                last_error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )
        .map_err(|e| format!("init worker_nodes: {e}"))?;
        Self::ensure_column(
            &conn,
            "worker_nodes",
            "auto_sync_configs",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        Self::ensure_column(&conn, "worker_nodes", "synced_config_hash", "TEXT")?;
        Self::ensure_column(&conn, "worker_nodes", "synced_config_at", "TEXT")?;
        Self::ensure_column(&conn, "chats", "title_locked", "INTEGER NOT NULL DEFAULT 0")?;
        Self::ensure_column(&conn, "chats", "topic_divergence_json", "TEXT")?;
        Self::ensure_column(&conn, "chats", "dismissed_divergence_message_id", "TEXT")?;
        Self::ensure_column(&conn, "chats", "work_overlap_json", "TEXT")?;
        Self::ensure_column(&conn, "chats", "dismissed_overlap_work_id", "TEXT")?;
        Self::ensure_column(&conn, "chats", "routing_suggestion_json", "TEXT")?;
        Self::ensure_column(&conn, "chats", "dismissed_routing_key", "TEXT")?;
        Self::ensure_column(&conn, "chats", "agent_id", "TEXT NOT NULL DEFAULT 'claude'")?;
        Self::ensure_column(&conn, "chats", "branch", "TEXT")?;
        Self::ensure_column(&conn, "chats", "worktree_path", "TEXT")?;
        Self::ensure_column(&conn, "chats", "handoff_from_chat_id", "TEXT")?;
        Self::ensure_column(&conn, "chats", "parent_chat_id", "TEXT")?;
        Self::ensure_column(&conn, "chats", "quoted_text", "TEXT")?;
        Self::ensure_column(&conn, "chats", "archived", "INTEGER NOT NULL DEFAULT 0")?;
        Self::ensure_column(&conn, "chats", "is_orchestrator", "INTEGER NOT NULL DEFAULT 0")?;
        Self::ensure_column(&conn, "chats", "context_usage_json", "TEXT")?;
        Self::ensure_column(&conn, "chats", "created_by", "TEXT")?;
        Self::ensure_column(&conn, "chats", "inbox_state", "TEXT")?;
        Self::ensure_column(&conn, "chats", "inbox_badge", "TEXT")?;
        Self::ensure_column(&conn, "chats", "inbox_summary", "TEXT")?;
        Self::ensure_column(&conn, "chats", "inbox_draft_prompt", "TEXT")?;
        Self::ensure_column(&conn, "chats", "inbox_context_json", "TEXT")?;
        Self::ensure_column(
            &conn,
            "chat_messages",
            "thoughts_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "chat_messages",
            "tool_calls_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "chat_messages",
            "plan_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "chat_messages",
            "context_items_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        Self::ensure_column(
            &conn,
            "chat_messages",
            "hidden",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        crate::coordination::work::init_work_tables(&conn)?;
        crate::coordination::orchestrator::init_orchestrator_tables(&conn)?;
        Self::migrate_claude_56_defaults_once(&conn)?;
        Self::migrate_claude_56_build_default_once(&conn)?;
        Self::migrate_opus_orchestrator_build_default_once(&conn)?;
        Self::migrate_claude_56_dispatcher_default_once(&conn)?;
        Self::migrate_delete_normal_chats_once(&conn)?;
        Ok(())
    }

    pub(crate) fn with_conn<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&Connection) -> Result<T, String>,
    {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        f(&conn)
    }

    fn ensure_column(
        conn: &Connection,
        table: &str,
        column: &str,
        definition: &str,
    ) -> Result<(), String> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|e| format!("pragma table_info({table}): {e}"))?;
        let existing: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if !existing.iter().any(|c| c == column) {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                [],
            )
            .map_err(|e| format!("alter table {table} add {column}: {e}"))?;
        }
        Ok(())
    }

    /// One-time idempotent backfill enabling `default_use_worktree = 1` on legacy projects
    /// created before the schema default switched to worktrees by default.
    fn migrate_projects_default_use_worktree_once(conn: &Connection) -> Result<(), String> {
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

    /// The chat area is gone, so its chats are deleted once. The launcher's own chats, threads,
    /// projects, work board items, attachments and worktrees are left alone.
    fn migrate_delete_normal_chats_once(conn: &Connection) -> Result<(), String> {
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
    fn migrate_claude_56_defaults_once(conn: &Connection) -> Result<(), String> {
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
    fn migrate_claude_56_build_default_once(conn: &Connection) -> Result<(), String> {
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
    fn migrate_opus_orchestrator_build_default_once(conn: &Connection) -> Result<(), String> {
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
    fn migrate_claude_56_dispatcher_default_once(conn: &Connection) -> Result<(), String> {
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

    // ========================================================================
    // Chats
    // ========================================================================

    const CHAT_SELECT_COLS: &'static str = "id, title, model, agent_id, project_id, branch, worktree_path, archived, is_orchestrator, context_usage_json, last_message_preview, last_message_at, created_at, updated_at";

    fn row_to_chat(r: &rusqlite::Row<'_>) -> rusqlite::Result<Chat> {
        let usage_json: Option<String> = r.get(9)?;
        let context_usage = usage_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<ContextWindowUsage>(s).ok());
        Ok(Chat {
            id: r.get(0)?,
            title: r.get(1)?,
            model: r.get(2)?,
            agent_id: r.get::<_, String>(3).unwrap_or_else(|_| "agy".to_string()),
            project_id: r.get(4)?,
            branch: r.get(5)?,
            worktree_path: r.get(6)?,
            archived: r.get::<_, i64>(7).unwrap_or(0) != 0,
            is_orchestrator: r.get::<_, i64>(8).unwrap_or(0) != 0,
            context_usage,
            last_message_preview: r.get(10)?,
            last_message_at: r.get(11)?,
            created_at: r.get(12)?,
            updated_at: r.get(13)?,
        })
    }

    pub fn get_active_orchestrator_chat(&self) -> Result<Option<Chat>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM chats WHERE is_orchestrator = 1 AND archived = 0 ORDER BY updated_at DESC, created_at DESC LIMIT 1",
                Self::CHAT_SELECT_COLS
            ),
            [],
            Self::row_to_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_orchestrator_chat(&self, agent_id: &str, model: &str) -> Result<Chat, String> {
        let now = Utc::now().to_rfc3339();
        let id = format!("chat-{}", Uuid::new_v4());
        let agent_id = {
            let trimmed = agent_id.trim();
            if trimmed.is_empty() {
                "claude".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let model = {
            let trimmed = model.trim();
            if trimmed.is_empty() {
                "sonnet-low".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO chats (id, title, title_locked, model, agent_id, pinned, archived, is_orchestrator, last_message_preview, last_message_at, created_at, updated_at)
             VALUES (?1, 'Orchestrator', 1, ?2, ?3, 0, 0, 1, '', '', ?4, ?4)",
            params![id, model, agent_id, now],
        )
        .map_err(|e| e.to_string())?;

        Ok(Chat {
            id,
            title: "Orchestrator".to_string(),
            model,
            agent_id,
            project_id: None,
            branch: None,
            worktree_path: None,
            archived: false,
            is_orchestrator: true,
            context_usage: None,
            last_message_preview: String::new(),
            last_message_at: String::new(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_chat(&self, id: &str) -> Result<Option<Chat>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!("SELECT {} FROM chats WHERE id = ?1", Self::CHAT_SELECT_COLS),
            params![id],
            Self::row_to_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub fn create_chat(&self, req: CreateChatReq) -> Result<Chat, String> {
        let now = Utc::now().to_rfc3339();
        let chat = Chat {
            id: format!("chat-{}", Uuid::new_v4()),
            title: req.title.unwrap_or_else(|| "New Chat".to_string()),
            model: req.model.unwrap_or_else(|| "sonnet-high".to_string()),
            agent_id: req.agent_id.unwrap_or_else(|| "claude".to_string()),
            project_id: req.project_id,
            branch: req.branch,
            worktree_path: req.worktree_path,
            archived: false,
            is_orchestrator: false,
            context_usage: None,
            last_message_preview: String::new(),
            last_message_at: String::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO chats (id, title, model, agent_id, project_id, branch, worktree_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                chat.id,
                chat.title,
                chat.model,
                chat.agent_id,
                chat.project_id,
                chat.branch,
                chat.worktree_path,
                chat.created_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(chat)
    }

    pub fn update_chat(&self, id: &str, req: UpdateChatReq) -> Result<Option<Chat>, String> {
        let Some(mut chat) = self.get_chat(id)? else {
            return Ok(None);
        };
        let given = |value: Option<String>| {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(title) = given(req.title) {
            chat.title = title;
        }
        if let Some(model) = given(req.model) {
            chat.model = model;
        }
        if let Some(agent_id) = given(req.agent_id) {
            chat.agent_id = agent_id;
        }
        if let Some(archived) = req.archived {
            chat.archived = archived;
        }
        chat.updated_at = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET title = ?1, model = ?2, agent_id = ?3, archived = ?4, updated_at = ?5 WHERE id = ?6",
            params![
                chat.title,
                chat.model,
                chat.agent_id,
                chat.archived as i64,
                chat.updated_at,
                chat.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(chat))
    }

    // ========================================================================
    // Persisted ACP Sessions
    // ========================================================================

    pub fn get_acp_session(
        &self,
        chat_id: &str,
        agent_id: &str,
        cwd: &str,
    ) -> Result<Option<PersistedAcpSession>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT chat_id, agent_id, cwd, session_id, sent_message_ids_json, model, last_context_size
             FROM acp_sessions
             WHERE chat_id = ?1 AND agent_id = ?2 AND cwd = ?3",
            params![chat_id, agent_id, cwd],
            |r| {
                let sent_json: String = r.get(4)?;
                let last_ctx: Option<i64> = r.get(6)?;
                Ok(PersistedAcpSession {
                    chat_id: r.get(0)?,
                    agent_id: r.get(1)?,
                    cwd: r.get(2)?,
                    session_id: r.get(3)?,
                    sent_message_ids: serde_json::from_str(&sent_json).unwrap_or_default(),
                    model: r.get(5)?,
                    last_context_size: last_ctx.and_then(|v| u64::try_from(v).ok()),
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn upsert_acp_session(&self, session: &PersistedAcpSession) -> Result<(), String> {
        let sent_json =
            serde_json::to_string(&session.sent_message_ids).map_err(|e| e.to_string())?;
        let last_ctx = session
            .last_context_size
            .and_then(|v| i64::try_from(v).ok());
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO acp_sessions (
                chat_id, agent_id, cwd, session_id, sent_message_ids_json, model, last_context_size, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(chat_id, agent_id, cwd) DO UPDATE SET
                session_id = excluded.session_id,
                sent_message_ids_json = excluded.sent_message_ids_json,
                model = excluded.model,
                last_context_size = excluded.last_context_size,
                updated_at = excluded.updated_at",
            params![
                session.chat_id,
                session.agent_id,
                session.cwd,
                session.session_id,
                sent_json,
                session.model,
                last_ctx,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_acp_session(
        &self,
        chat_id: &str,
        agent_id: &str,
        cwd: &str,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let affected = conn
            .execute(
                "DELETE FROM acp_sessions WHERE chat_id = ?1 AND agent_id = ?2 AND cwd = ?3",
                params![chat_id, agent_id, cwd],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    }

    pub fn delete_acp_sessions_for_chat(&self, chat_id: &str) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let affected = conn
            .execute("DELETE FROM acp_sessions WHERE chat_id = ?1", params![chat_id])
            .map_err(|e| e.to_string())?;
        Ok(affected)
    }

    pub fn touch_chat_preview(
        &self,
        chat_id: &str,
        content: &str,
        attachments: &[Attachment],
    ) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        let preview = preview_from_content(content, attachments);
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET last_message_preview = ?1, last_message_at = ?2, updated_at = ?2 WHERE id = ?3",
            params![preview, now, chat_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_chat_context_usage(
        &self,
        chat_id: &str,
        usage: Option<&ContextWindowUsage>,
    ) -> Result<(), String> {
        let usage_json = match usage {
            Some(u) => Some(serde_json::to_string(u).map_err(|e| e.to_string())?),
            None => None,
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET context_usage_json = ?1 WHERE id = ?2",
            params![usage_json, chat_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ========================================================================
    // Chat Messages
    // ========================================================================

    pub fn list_messages(&self, chat_id: &str) -> Result<Vec<ChatMessage>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, model, attachments_json, thoughts_json, tool_calls_json, plan_json, context_items_json, created_at, hidden
                 FROM chat_messages
                 WHERE chat_id = ?1
                 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![chat_id], |r| {
                let att_json: String = r.get(5)?;
                let thoughts_json: String = r.get(6)?;
                let tools_json: String = r.get(7)?;
                let plan_json: String = r.get(8)?;
                let ctx_json: String = r.get(9)?;
                Ok(ChatMessage {
                    id: r.get(0)?,
                    chat_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    model: r.get(4)?,
                    attachments: serde_json::from_str(&att_json).unwrap_or_default(),
                    thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
                    tool_calls: serde_json::from_str(&tools_json).unwrap_or_default(),
                    plan: serde_json::from_str(&plan_json).unwrap_or_default(),
                    context_items: serde_json::from_str(&ctx_json).unwrap_or_default(),
                    hidden: r.get::<_, i64>(11).unwrap_or(0) != 0,
                    created_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    #[cfg(test)]
    pub fn create_message(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
    ) -> Result<ChatMessage, String> {
        self.create_message_full(
            chat_id,
            role,
            content,
            model,
            attachments,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_message_full(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
        thoughts: Vec<String>,
        tool_calls: Vec<ToolCallRecord>,
        plan: Vec<PlanEntry>,
        context_items: Vec<AttachedContextItem>,
    ) -> Result<ChatMessage, String> {
        self.create_message_full_hidden(
            chat_id,
            role,
            content,
            model,
            attachments,
            thoughts,
            tool_calls,
            plan,
            context_items,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_message_full_hidden(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
        thoughts: Vec<String>,
        tool_calls: Vec<ToolCallRecord>,
        plan: Vec<PlanEntry>,
        context_items: Vec<AttachedContextItem>,
        hidden: bool,
    ) -> Result<ChatMessage, String> {
        let id = format!("msg-{}", Uuid::new_v4());
        let now = Utc::now().to_rfc3339();
        let att_json = serde_json::to_string(&attachments).map_err(|e| e.to_string())?;
        let thoughts_json = serde_json::to_string(&thoughts).map_err(|e| e.to_string())?;
        let tools_json = serde_json::to_string(&tool_calls).map_err(|e| e.to_string())?;
        let plan_json = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
        let ctx_json = serde_json::to_string(&context_items).map_err(|e| e.to_string())?;
        {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO chat_messages (id, chat_id, role, content, model, attachments_json, thoughts_json, tool_calls_json, plan_json, context_items_json, hidden, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![id, chat_id, role, content, model, att_json, thoughts_json, tools_json, plan_json, ctx_json, if hidden { 1 } else { 0 }, now],
            )
            .map_err(|e| e.to_string())?;
        }
        if !hidden {
            self.touch_chat_preview(chat_id, content, &attachments)?;
        }
        Ok(ChatMessage {
            id,
            chat_id: chat_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            model: model.map(str::to_string),
            attachments,
            thoughts,
            tool_calls,
            plan,
            context_items,
            hidden,
            created_at: now,
        })
    }

    // ========================================================================
    // Projects (Local Repo Folders)
    // ========================================================================

    fn migrate_projects_ticket_prefix(conn: &Connection) -> Result<(), String> {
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

    fn map_project_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
        let team_keys_raw: String = r.get::<_, Option<String>>(10)?.unwrap_or_default();
        let proj_ids_raw: String = r.get::<_, Option<String>>(11)?.unwrap_or_default();
        let run_cmds_raw: String = r.get::<_, Option<String>>(13)?.unwrap_or_default();
        Ok(Project {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            path: r.get(3)?,
            color: r.get(4)?,
            default_branch: r.get(5)?,
            default_use_worktree: r.get::<_, i64>(6).unwrap_or(1) != 0,
            auto_push_on_merge: r.get::<_, i64>(7).unwrap_or(1) != 0,
            linear_team_keys: serde_json::from_str(&team_keys_raw).unwrap_or_default(),
            linear_project_ids: serde_json::from_str(&proj_ids_raw).unwrap_or_default(),
            run_commands: serde_json::from_str(&run_cmds_raw).unwrap_or_default(),
            default_node_id: r.get(14)?,
            created_at: r.get(8)?,
            updated_at: r.get(9)?,
            ticket_prefix: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
        })
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id
                 FROM projects ORDER BY name COLLATE NOCASE ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_project_row)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn get_project(&self, id: &str) -> Result<Option<Project>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id
             FROM projects WHERE id = ?1",
            params![id],
            Self::map_project_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_project(&self, req: CreateProjectReq) -> Result<Project, ProjectWriteError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(ProjectWriteError::Invalid(
                "Project name is required".to_string(),
            ));
        }
        let id = format!("proj-{}", Uuid::new_v4());
        let now = Utc::now().to_rfc3339();
        let path = req.path.unwrap_or_default().trim().to_string();
        let color = if req.color.trim().is_empty() {
            "#1884fc".to_string()
        } else {
            req.color.trim().to_string()
        };
        let description = req.description.trim().to_string();
        let default_use_worktree = req.default_use_worktree.unwrap_or(true);
        let auto_push_on_merge = req.auto_push_on_merge.unwrap_or(true);
        let linear_team_keys = normalize_string_list(req.linear_team_keys.unwrap_or_default(), true);
        let linear_project_ids =
            normalize_string_list(req.linear_project_ids.unwrap_or_default(), false);
        let run_commands = crate::models::sanitize_run_commands(req.run_commands.unwrap_or_default());
        let team_keys_json =
            serde_json::to_string(&linear_team_keys).unwrap_or_else(|_| "[]".into());
        let proj_ids_json =
            serde_json::to_string(&linear_project_ids).unwrap_or_else(|_| "[]".into());
        let run_cmds_json =
            serde_json::to_string(&run_commands).unwrap_or_else(|_| "[]".into());

        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;

        let mut used = HashSet::new();
        let mut avoid_linear = HashSet::new();
        let mut prefix_owners: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT name, ticket_prefix, linear_team_keys_json FROM projects")
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    ))
                })
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            for row in rows {
                let (existing_name, existing_prefix, keys_raw) =
                    row.map_err(|e| ProjectWriteError::Db(e.to_string()))?;
                let normalized = normalize_ticket_prefix(&existing_prefix);
                if !normalized.is_empty() {
                    used.insert(normalized.clone());
                    prefix_owners.push((normalized, existing_name));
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
        for key in &linear_team_keys {
            let k = normalize_ticket_prefix(key);
            if !k.is_empty() {
                avoid_linear.insert(k);
            }
        }

        let ticket_prefix = match req.ticket_prefix.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() => {
                let validated =
                    validate_ticket_prefix(raw).map_err(ProjectWriteError::Invalid)?;
                if let Some((_, owner_name)) =
                    prefix_owners.iter().find(|(p, _)| p == &validated)
                {
                    return Err(ProjectWriteError::Conflict(format!(
                        "Ticket prefix '{validated}' is already used by project '{owner_name}'"
                    )));
                }
                validated
            }
            _ => generate_ticket_prefix(name, &used, &avoid_linear),
        };

        let default_node_id = req
            .default_node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        conn.execute(
            "INSERT INTO projects (id, name, description, path, color, ticket_prefix, default_branch, default_use_worktree, auto_push_on_merge, linear_team_keys_json, linear_project_ids_json, run_commands_json, default_node_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
            params![
                id,
                name,
                description,
                path,
                color,
                ticket_prefix,
                if default_use_worktree { 1 } else { 0 },
                if auto_push_on_merge { 1 } else { 0 },
                team_keys_json,
                proj_ids_json,
                run_cmds_json,
                default_node_id,
                now
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{ticket_prefix}' is already in use"
                ))
            } else {
                ProjectWriteError::Db(e.to_string())
            }
        })?;

        Ok(Project {
            id,
            name: name.to_string(),
            description,
            path,
            color,
            ticket_prefix,
            default_branch: None,
            default_use_worktree,
            auto_push_on_merge,
            linear_team_keys,
            linear_project_ids,
            run_commands,
            default_node_id,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_project(
        &self,
        id: &str,
        req: UpdateProjectReq,
    ) -> Result<Option<Project>, ProjectWriteError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let Some(mut proj) = conn
            .query_row(
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id
                 FROM projects WHERE id = ?1",
                params![id],
                Self::map_project_row,
            )
            .optional()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?
        else {
            return Ok(None);
        };

        if let Some(raw_prefix) = req.ticket_prefix {
            let validated =
                validate_ticket_prefix(&raw_prefix).map_err(ProjectWriteError::Invalid)?;
            let conflict: Option<String> = conn
                .query_row(
                    "SELECT name FROM projects WHERE ticket_prefix = ?1 AND id != ?2 LIMIT 1",
                    params![validated, proj.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            if let Some(owner_name) = conflict {
                return Err(ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{validated}' is already used by project '{owner_name}'"
                )));
            }
            proj.ticket_prefix = validated;
        }
        if let Some(name) = req.name {
            let n = name.trim();
            if !n.is_empty() {
                proj.name = n.to_string();
            }
        }
        if let Some(desc) = req.description {
            proj.description = desc.trim().to_string();
        }
        if let Some(path) = req.path {
            proj.path = path.trim().to_string();
        }
        if let Some(color) = req.color {
            let c = color.trim();
            if !c.is_empty() {
                proj.color = c.to_string();
            }
        }
        if let Some(default_branch) = req.default_branch {
            let b = default_branch.trim();
            proj.default_branch = if b.is_empty() {
                None
            } else {
                Some(b.to_string())
            };
        }
        if let Some(default_use_worktree) = req.default_use_worktree {
            proj.default_use_worktree = default_use_worktree;
        }
        if let Some(auto_push_on_merge) = req.auto_push_on_merge {
            proj.auto_push_on_merge = auto_push_on_merge;
        }
        if let Some(keys) = req.linear_team_keys {
            proj.linear_team_keys = normalize_string_list(keys, true);
        }
        if let Some(ids) = req.linear_project_ids {
            proj.linear_project_ids = normalize_string_list(ids, false);
        }
        if let Some(cmds) = req.run_commands {
            proj.run_commands = crate::models::sanitize_run_commands(cmds);
        }
        if let Some(node) = req.default_node_id {
            let trimmed = node.trim();
            proj.default_node_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        proj.updated_at = Utc::now().to_rfc3339();
        let team_keys_json =
            serde_json::to_string(&proj.linear_team_keys).unwrap_or_else(|_| "[]".into());
        let proj_ids_json =
            serde_json::to_string(&proj.linear_project_ids).unwrap_or_else(|_| "[]".into());
        let run_cmds_json =
            serde_json::to_string(&proj.run_commands).unwrap_or_else(|_| "[]".into());

        conn.execute(
            "UPDATE projects SET name = ?1, description = ?2, path = ?3, color = ?4, ticket_prefix = ?5, default_branch = ?6, default_use_worktree = ?7, auto_push_on_merge = ?8, linear_team_keys_json = ?9, linear_project_ids_json = ?10, run_commands_json = ?11, default_node_id = ?12, updated_at = ?13 WHERE id = ?14",
            params![
                proj.name,
                proj.description,
                proj.path,
                proj.color,
                proj.ticket_prefix,
                proj.default_branch,
                if proj.default_use_worktree { 1 } else { 0 },
                if proj.auto_push_on_merge { 1 } else { 0 },
                team_keys_json,
                proj_ids_json,
                run_cmds_json,
                proj.default_node_id,
                proj.updated_at,
                proj.id
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{}' is already in use",
                    proj.ticket_prefix
                ))
            } else {
                ProjectWriteError::Db(e.to_string())
            }
        })?;
        Ok(Some(proj))
    }

    pub fn delete_project(&self, id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET project_id = NULL WHERE project_id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        let _ = conn.execute(
            "DELETE FROM project_repo_indexes WHERE project_id = ?1",
            params![id],
        );
        let affected = conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    }

    fn map_worker_node_row(
        r: &rusqlite::Row<'_>,
    ) -> rusqlite::Result<crate::worker::protocol::WorkerNodeRecord> {
        let status_raw: String = r.get(8)?;
        let cap_raw: String = r.get::<_, Option<String>>(9)?.unwrap_or_default();
        let tel_raw: String = r.get::<_, Option<String>>(10)?.unwrap_or_default();
        Ok(crate::worker::protocol::WorkerNodeRecord {
            id: r.get(0)?,
            name: r.get(1)?,
            tailscale_url: r.get(2)?,
            token_secret_key: r.get(3)?,
            enabled: r.get::<_, i64>(4).unwrap_or(1) != 0,
            auto_sync_configs: r.get::<_, i64>(5).unwrap_or(1) != 0,
            routing_priority: r.get::<_, i64>(6).unwrap_or(100) as i32,
            max_slots_override: r.get::<_, Option<i64>>(7)?.and_then(|v| u32::try_from(v).ok()),
            status: crate::worker::protocol::WorkerNodeStatus::parse(&status_raw),
            capabilities: serde_json::from_str(&cap_raw).unwrap_or_default(),
            telemetry: serde_json::from_str(&tel_raw).unwrap_or_default(),
            synced_config_hash: r.get(11)?,
            synced_config_at: r.get(12)?,
            last_seen_at: r.get(13)?,
            last_error: r.get(14)?,
            created_at: r.get(15)?,
            updated_at: r.get(16)?,
        })
    }

    const WORKER_NODE_COLS: &'static str = "id, name, tailscale_url, token_secret_key, enabled, auto_sync_configs, routing_priority, max_slots_override, status, capabilities_json, telemetry_json, synced_config_hash, synced_config_at, last_seen_at, last_error, created_at, updated_at";

    pub fn list_worker_nodes(&self) -> Result<Vec<crate::worker::protocol::WorkerNodeRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {} FROM worker_nodes ORDER BY routing_priority ASC, name COLLATE NOCASE ASC",
                Self::WORKER_NODE_COLS
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_worker_node_row)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn get_worker_node(
        &self,
        id: &str,
    ) -> Result<Option<crate::worker::protocol::WorkerNodeRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM worker_nodes WHERE id = ?1",
                Self::WORKER_NODE_COLS
            ),
            params![id],
            Self::map_worker_node_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn insert_worker_node(
        &self,
        rec: &crate::worker::protocol::WorkerNodeRecord,
    ) -> Result<(), String> {
        let cap_json = serde_json::to_string(&rec.capabilities).map_err(|e| e.to_string())?;
        let tel_json = serde_json::to_string(&rec.telemetry).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO worker_nodes (id, name, tailscale_url, token_secret_key, enabled, auto_sync_configs, routing_priority, max_slots_override, status, capabilities_json, telemetry_json, synced_config_hash, synced_config_at, last_seen_at, last_error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                rec.id,
                rec.name,
                rec.tailscale_url,
                rec.token_secret_key,
                if rec.enabled { 1i64 } else { 0i64 },
                if rec.auto_sync_configs { 1i64 } else { 0i64 },
                rec.routing_priority as i64,
                rec.max_slots_override.map(|v| v as i64),
                rec.status.as_str(),
                cap_json,
                tel_json,
                rec.synced_config_hash,
                rec.synced_config_at,
                rec.last_seen_at,
                rec.last_error,
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                format!("A worker node is already paired at {}", rec.tailscale_url)
            } else {
                e.to_string()
            }
        })?;
        Ok(())
    }

    pub fn update_worker_node(
        &self,
        id: &str,
        req: &crate::worker::protocol::PatchWorkerReq,
    ) -> Result<Option<crate::worker::protocol::WorkerNodeRecord>, String> {
        let Some(mut rec) = self.get_worker_node(id)? else {
            return Ok(None);
        };
        if let Some(name) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            rec.name = name.to_string();
        }
        if let Some(enabled) = req.enabled {
            rec.enabled = enabled;
        }
        if let Some(auto_sync) = req.auto_sync_configs {
            rec.auto_sync_configs = auto_sync;
        }
        if let Some(priority) = req.routing_priority {
            rec.routing_priority = priority;
        }
        if let Some(override_slots) = req.max_slots_override {
            rec.max_slots_override = override_slots.map(|v| v.clamp(1, 32));
        }
        rec.updated_at = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE worker_nodes SET name = ?1, enabled = ?2, auto_sync_configs = ?3, routing_priority = ?4, max_slots_override = ?5, updated_at = ?6 WHERE id = ?7",
            params![
                rec.name,
                if rec.enabled { 1i64 } else { 0i64 },
                if rec.auto_sync_configs { 1i64 } else { 0i64 },
                rec.routing_priority as i64,
                rec.max_slots_override.map(|v| v as i64),
                rec.updated_at,
                rec.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(rec))
    }

    pub fn update_worker_node_runtime(
        &self,
        id: &str,
        status: crate::worker::protocol::WorkerNodeStatus,
        capabilities: Option<&crate::worker::protocol::WorkerCapabilities>,
        telemetry: Option<&crate::worker::protocol::WorkerTelemetry>,
        synced_config_hash: Option<Option<&str>>,
        synced_config_at: Option<Option<&str>>,
        last_seen_at: Option<&str>,
        last_error: Option<Option<&str>>,
    ) -> Result<Option<crate::worker::protocol::WorkerNodeRecord>, String> {
        let Some(mut rec) = self.get_worker_node(id)? else {
            return Ok(None);
        };
        rec.status = status;
        if let Some(cap) = capabilities {
            rec.capabilities = cap.clone();
        }
        if let Some(tel) = telemetry {
            rec.telemetry = tel.clone();
        }
        if let Some(hash) = synced_config_hash {
            rec.synced_config_hash = hash.map(str::to_string);
        }
        if let Some(at) = synced_config_at {
            rec.synced_config_at = at.map(str::to_string);
        }
        if let Some(seen) = last_seen_at {
            rec.last_seen_at = Some(seen.to_string());
        }
        if let Some(err) = last_error {
            rec.last_error = err.map(str::to_string);
        }
        rec.updated_at = Utc::now().to_rfc3339();
        let cap_json = serde_json::to_string(&rec.capabilities).map_err(|e| e.to_string())?;
        let tel_json = serde_json::to_string(&rec.telemetry).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE worker_nodes SET status = ?1, capabilities_json = ?2, telemetry_json = ?3, synced_config_hash = ?4, synced_config_at = ?5, last_seen_at = ?6, last_error = ?7, updated_at = ?8 WHERE id = ?9",
            params![
                rec.status.as_str(),
                cap_json,
                tel_json,
                rec.synced_config_hash,
                rec.synced_config_at,
                rec.last_seen_at,
                rec.last_error,
                rec.updated_at,
                rec.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(rec))
    }

    pub fn delete_worker_node(&self, id: &str) -> Result<Option<crate::worker::protocol::WorkerNodeRecord>, String> {
        let existing = self.get_worker_node(id)?;
        if existing.is_some() {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM worker_nodes WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        Ok(existing)
    }

    // ========================================================================
    // Project Repo Indexes
    // ========================================================================

    pub fn upsert_repo_index(
        &self,
        index: &crate::workspace::repo_index::ProjectRepoIndex,
    ) -> Result<(), String> {
        let json = serde_json::to_string(index).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO project_repo_indexes (project_id, structural_hash, index_json, indexed_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![index.project_id, index.structural_hash, json, index.indexed_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_repo_index(
        &self,
        project_id: &str,
    ) -> Result<Option<crate::workspace::repo_index::ProjectRepoIndex>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT index_json FROM project_repo_indexes WHERE project_id = ?1",
                params![project_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match val {
            Some(raw) => Ok(serde_json::from_str(&raw).ok()),
            None => Ok(None),
        }
    }

    pub fn list_repo_indexes(
        &self,
    ) -> Result<Vec<crate::workspace::repo_index::ProjectRepoIndex>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT index_json FROM project_repo_indexes ORDER BY indexed_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows.flatten() {
            if let Ok(parsed) =
                serde_json::from_str::<crate::workspace::repo_index::ProjectRepoIndex>(&row)
            {
                out.push(parsed);
            }
        }
        Ok(out)
    }

    // ========================================================================
    // Settings
    // ========================================================================

    pub(crate) fn setting_value(conn: &Connection, key: &str) -> Result<Option<String>, String> {
        conn.query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub(crate) fn save_setting_value(
        conn: &Connection,
        key: &str,
        value_json: &str,
    ) -> Result<(), String> {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, ?2)",
            params![key, value_json],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut settings: AppSettings = match val {
            Some(s) => match serde_json::from_str(&s) {
                Ok(parsed) => parsed,
                Err(e) => {
                    eprintln!("Warning: corrupt settings JSON in database, using defaults: {e}");
                    AppSettings::default()
                }
            },
            None => AppSettings::default(),
        };
        settings.antigravity_permission_mode =
            normalize_antigravity_permission_mode(&settings.antigravity_permission_mode);
        settings.claude_permission_mode =
            normalize_claude_permission_mode(&settings.claude_permission_mode);
        settings.acp_permission_mode =
            normalize_acp_permission_mode(&settings.acp_permission_mode);
        settings.orchestrator_canvas_mode =
            crate::models::normalize_orchestrator_canvas_mode(&settings.orchestrator_canvas_mode);
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('app', ?1)",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_cached_claude_usage(
        &self,
    ) -> Result<Option<crate::models::AntigravityUsageResponse>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'claude_acp_usage'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match val {
            Some(s) => Ok(serde_json::from_str(&s).ok()),
            None => Ok(None),
        }
    }

    pub fn save_cached_claude_usage(
        &self,
        usage: &crate::models::AntigravityUsageResponse,
    ) -> Result<(), String> {
        let json = serde_json::to_string(usage).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES ('claude_acp_usage', ?1)",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn patch_settings(&self, req: PatchSettingsReq) -> Result<AppSettings, String> {
        let mut s = self.get_settings()?;
        if let Some(v) = req.user_name {
            s.user_name = v.trim().to_string();
        }
        if let Some(v) = req.theme {
            s.theme = v;
        }
        if let Some(v) = req.accent {
            s.accent = v;
        }
        if let Some(v) = req.send_with_cmd_enter {
            s.send_with_cmd_enter = v;
        }
        if let Some(v) = req.execution_mode {
            s.execution_mode = v;
        }
        if let Some(v) = req.antigravity_cli_path {
            s.antigravity_cli_path = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_model {
            s.antigravity_model = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_agent {
            s.antigravity_agent = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_minimal_customizations {
            s.antigravity_minimal_customizations = v;
        }
        if let Some(v) = req.antigravity_working_dir {
            s.antigravity_working_dir = v.trim().to_string();
        }
        if let Some(v) = req.antigravity_permission_mode {
            s.antigravity_permission_mode = normalize_antigravity_permission_mode(&v);
        }
        if let Some(v) = req.claude_cli_path {
            s.claude_cli_path = v.trim().to_string();
        }
        if let Some(v) = req.claude_model {
            s.claude_model = v.trim().to_string();
        }
        if let Some(v) = req.claude_permission_mode {
            s.claude_permission_mode = normalize_claude_permission_mode(&v);
        }
        if let Some(v) = req.acp_permission_mode {
            s.acp_permission_mode = normalize_acp_permission_mode(&v);
        }
        if let Some(v) = req.claude_minimal_mode {
            s.claude_minimal_mode = v;
        }
        if let Some(v) = req.linear_api_key {
            s.linear_api_key = v.trim().to_string();
        }
        if let Some(v) = req.slack_bot_token {
            s.slack_bot_token = v.trim().to_string();
        }
        if let Some(v) = req.slack_user_token {
            s.slack_user_token = v.trim().to_string();
        }
        if let Some(v) = req.orchestration_dispatcher_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_dispatcher_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_dispatcher_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_dispatcher_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_main_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_main_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_main_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_main_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_build_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_build_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_build_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_build_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_build_writers {
            s.orchestration_build_writers = v
                .into_iter()
                .filter_map(|(k, val)| {
                    let key = k.trim().to_ascii_lowercase();
                    let writer = val.trim().to_string();
                    (!key.is_empty() && !writer.is_empty()).then_some((key, writer))
                })
                .collect();
        }
        if let Some(v) = req.orchestration_sub_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_sub_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_sub_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_sub_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_chat_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_chat_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_modeling_3d_agent {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_modeling_3d_agent = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestration_modeling_3d_model {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                s.orchestration_modeling_3d_model = trimmed.to_string();
            }
        }
        if let Some(v) = req.orchestrator_canvas_mode {
            s.orchestrator_canvas_mode = crate::models::normalize_orchestrator_canvas_mode(&v);
        }
        if let Some(v) = req.auto_resume_threads {
            s.auto_resume_threads = v;
        }
        if let Some(v) = req.auto_generate_plan_explainer_video {
            s.auto_generate_plan_explainer_video = v;
        }
        if let Some(v) = req.onboarding_completed_at {
            s.onboarding_completed_at = v.trim().to_string();
        }
        if let Some(v) = req.dev_auto_fix_errors {
            s.dev_auto_fix_errors = v;
        }
        if let Some(v) = req.auto_switch_on_provider_limit {
            s.auto_switch_on_provider_limit = v;
        }
        if let Some(v) = req.fallback_on_claude_limit {
            s.fallback_on_claude_limit = v.normalized();
        }
        if let Some(v) = req.fallback_on_antigravity_limit {
            s.fallback_on_antigravity_limit = v.normalized();
        }
        if let Some(v) = req.model_presets {
            let mut seen = std::collections::HashSet::new();
            s.model_presets = v
                .into_iter()
                .filter_map(ModelPreset::normalized)
                .filter(|preset| seen.insert(preset.id.clone()))
                .collect();
        }
        if let Some(v) = req.compute_caps_enabled {
            s.compute_caps_enabled = v;
        }
        if let Some(v) = req.compute_auto_pause_enabled {
            s.compute_auto_pause_enabled = v;
        }
        if let Some(v) = req.compute_max_cpu_pct {
            s.compute_max_cpu_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_gpu_pct {
            s.compute_max_gpu_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_ram_pct {
            s.compute_max_ram_pct = v.clamp(20, 100);
        }
        if let Some(v) = req.compute_max_concurrent_tasks {
            s.compute_max_concurrent_tasks = v.clamp(1, 16);
        }
        if let Some(v) = req.compute_max_heavy_commands {
            s.compute_max_heavy_commands = v.clamp(1, 8);
        }
        if let Some(v) = req.compute_sleep_idle_minutes {
            s.compute_sleep_idle_minutes = v.min(120);
        }
        if let Some(v) = req.compute_queue_paused {
            s.compute_queue_paused = v;
        }
        if let Some(v) = req.performance_strip_style {
            s.performance_strip_style = crate::models::normalize_performance_strip_style(&v);
        }
        if let Some(v) = req.ticket_manager_autopilot {
            s.ticket_manager_autopilot = v;
        }
        if let Some(v) = req.ticket_manager_move_to_started {
            s.ticket_manager_move_to_started = v;
        }
        self.save_settings(&s)?;
        Ok(s)
    }

    // ========================================================================
    // Browser Screenshots & Approval Audit Log
    // ========================================================================

    pub fn save_screenshot(&self, s: &BrowserScreenshot) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO screenshots (id, chat_id, page_url, title, filename, path, url, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![s.id, s.chat_id, s.page_url, s.title, s.filename, s.path, s.url, s.created_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_approval_record(&self, rec: &ApprovalRequestRecord) -> Result<(), String> {
        let payload_json = serde_json::to_string(&rec.payload).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO approval_requests (id, chat_id, source, action, summary, payload_json, status, reason, created_at, resolved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                rec.id,
                rec.chat_id,
                rec.source,
                rec.action,
                rec.summary,
                payload_json,
                rec.status,
                rec.reason,
                rec.created_at,
                rec.resolved_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn has_approved_approval(&self, chat_id: &str, action: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM approval_requests
             WHERE chat_id = ?1 AND action = ?2 AND status = 'approved')",
            params![chat_id, action],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    pub fn list_approval_records(&self, limit: usize) -> Result<Vec<ApprovalRequestRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, source, action, summary, payload_json, status, reason, created_at, resolved_at
                 FROM approval_requests ORDER BY created_at DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                let payload_str: String = r.get(5)?;
                Ok(ApprovalRequestRecord {
                    id: r.get(0)?,
                    chat_id: r.get(1)?,
                    source: r.get(2)?,
                    action: r.get(3)?,
                    summary: r.get(4)?,
                    payload: serde_json::from_str(&payload_str).unwrap_or(serde_json::Value::Null),
                    status: r.get(6)?,
                    reason: r.get(7)?,
                    created_at: r.get(8)?,
                    resolved_at: r.get(9)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    // ========================================================================
    // Search
    // ========================================================================

    // ========================================================================
    // Change Guides Cache & Reviewed Files Persistence
    // ========================================================================

    pub fn get_review_ranking(&self, subject: &str, ranking_key: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT ranking_json FROM review_rankings WHERE subject = ?1 AND ranking_key = ?2",
            params![subject, ranking_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn insert_review_ranking_if_absent(&self, subject: &str, ranking_key: &str, ranking_json: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO review_rankings (subject, ranking_key, ranking_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![subject, ranking_key, ranking_json, Utc::now().to_rfc3339()],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_review_ranking(&self, subject: &str, ranking_key: &str, ranking_json: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO review_rankings (subject, ranking_key, ranking_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(subject, ranking_key) DO UPDATE SET
                ranking_json = excluded.ranking_json,
                updated_at = excluded.updated_at",
            params![subject, ranking_key, ranking_json, Utc::now().to_rfc3339()],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chat_and_message_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let chat = db
            .create_chat(CreateChatReq {
                title: Some("Hello World".into()),
                model: Some("neon".into()),
                project_id: None,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(chat.title, "Hello World");

        db.create_message(&chat.id, "user", "First question", None, vec![])
            .unwrap();
        db.create_message(
                &chat.id,
                "assistant",
                "First answer",
                Some("neon"),
                vec![],
            )
            .unwrap();
        assert_eq!(db.list_messages(&chat.id).unwrap().len(), 2);
    }

    #[test]
    fn test_project_crud_and_unlink_on_delete() {
        let db = Database::open_in_memory().unwrap();
        let proj = db
            .create_project(CreateProjectReq {
                name: "Roger".into(),
                description: "Main repo".into(),
                path: Some("/tmp/roger".into()),
                color: "#1884fc".into(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        let chat = db
            .create_chat(CreateChatReq {
                title: Some("Repo chat".into()),
                model: None,
                project_id: Some(proj.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(chat.project_id.as_deref(), Some(proj.id.as_str()));

        assert!(db.delete_project(&proj.id).unwrap());
        let reloaded = db.get_chat(&chat.id).unwrap().unwrap();
        assert_eq!(reloaded.project_id, None);
    }

    #[test]
    fn test_open_tolerates_legacy_team_tables() {
        let dir = std::env::temp_dir().join(format!("roger-legacy-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        {
            let conn = Connection::open(dir.join("clankers.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE team_personas (id TEXT PRIMARY KEY, name TEXT);
                 INSERT INTO team_personas VALUES ('pm', 'PM');",
            )
            .unwrap();
        }
        let db = Database::open(&dir).unwrap();
        assert!(db.get_active_orchestrator_chat().is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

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
    fn create_and_update_project_ticket_prefix_validation_and_conflicts() {
        let db = Database::open_in_memory().unwrap();
        let roger = db
            .create_project(CreateProjectReq {
                name: "roger".into(),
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
        assert_eq!(roger.ticket_prefix, "ROGER");

        let custom = db
            .create_project(CreateProjectReq {
                name: "custom".into(),
                description: String::new(),
                path: None,
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                linear_team_keys: Some(vec!["ENG".into()]),
                linear_project_ids: None,
                ticket_prefix: Some(" eng ".into()),
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        assert_eq!(custom.ticket_prefix, "ENG");

        let invalid = db.create_project(CreateProjectReq {
            name: "bad".into(),
            description: String::new(),
            path: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: Some("R".into()),
            run_commands: None,
            default_node_id: None,
        });
        assert!(matches!(invalid, Err(ProjectWriteError::Invalid(_))));

        let conflict = db.create_project(CreateProjectReq {
            name: "dup".into(),
            description: String::new(),
            path: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: Some("roger".into()),
            run_commands: None,
            default_node_id: None,
        });
        assert!(matches!(conflict, Err(ProjectWriteError::Conflict(_))));

        let empty_update = db.update_project(
            &custom.id,
            UpdateProjectReq {
                ticket_prefix: Some("   ".into()),
                ..Default::default()
            },
        );
        assert!(matches!(empty_update, Err(ProjectWriteError::Invalid(_))));

        let conflict_update = db.update_project(
            &custom.id,
            UpdateProjectReq {
                ticket_prefix: Some("ROGER".into()),
                ..Default::default()
            },
        );
        assert!(matches!(
            conflict_update,
            Err(ProjectWriteError::Conflict(_))
        ));

        let renamed = db
            .update_project(
                &custom.id,
                UpdateProjectReq {
                    ticket_prefix: Some("cstm".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(renamed.ticket_prefix, "CSTM");
    }
}
