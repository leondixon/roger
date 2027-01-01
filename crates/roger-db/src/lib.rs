mod acp_sessions;
mod approvals;
mod base_health;
mod chats;
mod devices;
mod migrations;
mod orchestrator_schema;
mod projects;
mod repo_indexes;
mod review_rankings;
mod screenshots;
mod settings;
mod work_tables;
mod worker_nodes;

pub use acp_sessions::PersistedAcpSession;
pub use base_health::{BaseHealthRecord, BaseHealthStatus};
pub use devices::DeviceRecord;
pub use orchestrator_schema::init_orchestrator_tables;
pub use projects::ProjectWriteError;
pub use work_tables::init_work_tables;

use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub(crate) fn is_unique_constraint_error(err: &rusqlite::Error) -> bool {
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
        screenshots::init_schema(&conn)?;
        approvals::init_schema(&conn)?;
        acp_sessions::init_schema(&conn)?;
        review_rankings::init_schema(&conn)?;
        migrations::drop_retired_tables(&conn)?;
        repo_indexes::init_schema(&conn)?;
        projects::ensure_columns(&conn)?;
        migrations::migrate_projects_default_use_worktree_once(&conn)?;
        migrations::migrate_projects_ticket_prefix(&conn)?;
        worker_nodes::init_schema(&conn)?;
        devices::init_schema(&conn)?;
        chats::ensure_columns(&conn)?;
        work_tables::init_work_tables(&conn)?;
        orchestrator_schema::init_orchestrator_tables(&conn)?;
        migrations::migrate_claude_56_defaults_once(&conn)?;
        migrations::migrate_claude_56_build_default_once(&conn)?;
        migrations::migrate_opus_orchestrator_build_default_once(&conn)?;
        migrations::migrate_claude_56_dispatcher_default_once(&conn)?;
        migrations::migrate_two_layer_routing_v1(&conn)?;
        migrations::migrate_delete_normal_chats_once(&conn)?;
        migrations::migrate_define_slot_v1(&conn)?;
        Ok(())
    }

    pub fn with_conn<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&Connection) -> Result<T, String>,
    {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        f(&conn)
    }

    pub(crate) fn ensure_columns(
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
