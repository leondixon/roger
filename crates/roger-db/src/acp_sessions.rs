use super::Database;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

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

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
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

        CREATE INDEX IF NOT EXISTS idx_acp_sessions_chat
            ON acp_sessions(chat_id);
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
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

    pub fn has_acp_session(&self, chat_id: &str, agent_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM acp_sessions WHERE chat_id = ?1 AND agent_id = ?2)",
            params![chat_id, agent_id],
            |r| r.get(0),
        )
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
}
