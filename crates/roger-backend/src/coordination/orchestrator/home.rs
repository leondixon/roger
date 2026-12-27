use crate::db::Database;
use rusqlite::{params, Connection, OptionalExtension};

/// why: a thread runs only on its home Mac; the column is empty for threads that started here.
pub(super) const HERE: &str = "home_machine_id IS NULL";

pub(super) fn init(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_machines(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, home_machine_id TEXT);",
    )
    .map_err(|e| format!("init sync_machines: {e}"))?;
    let has_home: bool = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('orch_tasks') WHERE name='home_machine_id'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("inspect orch_tasks.home_machine_id: {e}"))?;
    if !has_home {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN home_machine_id TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.home_machine_id: {e}"))?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwayHome {
    pub machine: String,
    pub name: String,
}

pub fn away_home(conn: &Connection, task_id: &str) -> Result<Option<AwayHome>, String> {
    conn.query_row(
        "SELECT t.home_machine_id, COALESCE(m.name, 'another Mac')
         FROM orch_tasks t LEFT JOIN sync_machines m ON m.id = t.home_machine_id
         WHERE t.id = ?1 AND t.home_machine_id IS NOT NULL",
        [task_id],
        |r| {
            Ok(AwayHome {
                machine: r.get(0)?,
                name: r.get(1)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn machine_name(conn: &Connection, id: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT name FROM sync_machines WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// why: two agents working on one thread would undo each other.
pub fn must_run_here(db: &Database, task_id: &str) -> Result<(), String> {
    match db.with_conn(|conn| away_home(conn, task_id))? {
        Some(home) => Err(format!(
            "This thread runs on {}, so it can't be started here.",
            home.name
        )),
        None => Ok(()),
    }
}
