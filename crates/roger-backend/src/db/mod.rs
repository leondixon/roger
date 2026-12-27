mod acp_sessions;
mod chats;
mod migrations;
mod projects;
mod repo_indexes;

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

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("init schema: {e}"))?;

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
}
