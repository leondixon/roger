use super::Database;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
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
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
    pub(crate) fn get_review_ranking(
        &self,
        subject: &str,
        ranking_key: &str,
    ) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT ranking_json FROM review_rankings WHERE subject = ?1 AND ranking_key = ?2",
            params![subject, ranking_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub(crate) fn insert_review_ranking_if_absent(
        &self,
        subject: &str,
        ranking_key: &str,
        ranking_json: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO review_rankings (subject, ranking_key, ranking_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![subject, ranking_key, ranking_json, Utc::now().to_rfc3339()],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn upsert_review_ranking(
        &self,
        subject: &str,
        ranking_key: &str,
        ranking_json: &str,
    ) -> Result<(), String> {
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
