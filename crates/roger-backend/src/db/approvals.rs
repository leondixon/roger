use super::Database;
use crate::models::ApprovalRequestRecord;
use rusqlite::{params, Connection};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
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
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
    pub(crate) fn upsert_approval_record(&self, rec: &ApprovalRequestRecord) -> Result<(), String> {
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

    pub(crate) fn has_approved_approval(&self, chat_id: &str, action: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM approval_requests
             WHERE chat_id = ?1 AND action = ?2 AND status = 'approved')",
            params![chat_id, action],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    pub(crate) fn list_approval_records(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>, String> {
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
}
