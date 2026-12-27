use super::Database;
use crate::workspace::repo_index::ProjectRepoIndex;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS project_repo_indexes (
            project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
            structural_hash TEXT NOT NULL,
            index_json TEXT NOT NULL,
            indexed_at TEXT NOT NULL
        );
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
    pub(crate) fn upsert_repo_index(&self, index: &ProjectRepoIndex) -> Result<(), String> {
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

    pub(crate) fn get_repo_index(
        &self,
        project_id: &str,
    ) -> Result<Option<ProjectRepoIndex>, String> {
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

    pub(crate) fn list_repo_indexes(&self) -> Result<Vec<ProjectRepoIndex>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT index_json FROM project_repo_indexes ORDER BY indexed_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows.flatten() {
            if let Ok(parsed) = serde_json::from_str::<ProjectRepoIndex>(&row) {
                out.push(parsed);
            }
        }
        Ok(out)
    }
}
