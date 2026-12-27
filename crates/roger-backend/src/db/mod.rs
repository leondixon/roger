mod acp_sessions;
mod chats;
mod migrations;
mod projects;
mod repo_indexes;
mod settings;

pub(crate) use acp_sessions::PersistedAcpSession;
pub(crate) use projects::ProjectWriteError;

use crate::models::*;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
#[cfg(test)]
use uuid::Uuid;

pub(super) fn is_unique_constraint_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation
    )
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
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| format!("set busy timeout: {e}"))?;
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
            ",
        )
        .map_err(|e| format!("init schema: {e}"))?;

        settings::init_schema(&conn)?;
        projects::init_schema(&conn)?;
        chats::init_schema(&conn)?;

        conn.execute_batch(
            "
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
            ",
        )
        .map_err(|e| format!("init schema: {e}"))?;

        acp_sessions::init_schema(&conn)?;

        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS review_rankings (
                subject TEXT NOT NULL,
                ranking_key TEXT NOT NULL,
                ranking_json TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (subject, ranking_key)
            );
            ",
        )
        .map_err(|e| format!("init schema: {e}"))?;

        migrations::drop_retired_tables(&conn)?;
        repo_indexes::init_schema(&conn)?;
        projects::ensure_columns(&conn)?;
        migrations::migrate_projects_default_use_worktree_once(&conn)?;
        migrations::migrate_projects_ticket_prefix(&conn)?;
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
        Self::ensure_columns(
            &conn,
            "worker_nodes",
            &[
                ("auto_sync_configs", "INTEGER NOT NULL DEFAULT 1"),
                ("synced_config_hash", "TEXT"),
                ("synced_config_at", "TEXT"),
            ],
        )?;
        chats::ensure_columns(&conn)?;
        crate::coordination::work::init_work_tables(&conn)?;
        crate::coordination::orchestrator::init_orchestrator_tables(&conn)?;
        migrations::migrate_claude_56_defaults_once(&conn)?;
        migrations::migrate_claude_56_build_default_once(&conn)?;
        migrations::migrate_opus_orchestrator_build_default_once(&conn)?;
        migrations::migrate_claude_56_dispatcher_default_once(&conn)?;
        migrations::migrate_delete_normal_chats_once(&conn)?;
        Ok(())
    }

    pub(crate) fn with_conn<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&Connection) -> Result<T, String>,
    {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        f(&conn)
    }

    pub(super) fn ensure_columns(
        conn: &Connection,
        table: &str,
        columns: &[(&str, &str)],
    ) -> Result<(), String> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|e| format!("pragma table_info({table}): {e}"))?;
        let existing: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for &(column, definition) in columns {
            if !existing.iter().any(|c| c == column) {
                conn.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                    [],
                )
                .map_err(|e| format!("alter table {table} add {column}: {e}"))?;
            }
        }
        Ok(())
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
}
