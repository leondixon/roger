use super::Database;
use roger_backend_models::models::BrowserScreenshot;
use rusqlite::{params, Connection};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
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
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

impl Database {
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
}
