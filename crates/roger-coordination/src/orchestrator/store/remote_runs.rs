use super::{get_task, now_rfc3339};
use crate::orchestrator::types::OrchTaskStatus;
use crate::db::Database;
use rusqlite::params;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRunState {
    Waiting,
    Abandoned,
    Settled,
}

impl RemoteRunState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Abandoned => "abandoned",
            Self::Settled => "settled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteRun {
    pub task_id: String,
    pub run_id: String,
    pub node_id: String,
    pub base_sha: String,
    pub state: RemoteRunState,
    pub partial_message_ids: Vec<String>,
    pub session_token_hash: Option<String>,
}

const COLS: &str = "task_id, run_id, node_id, base_sha, state, partial_message_ids_json, session_token_hash";

fn row_to_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<RemoteRun> {
    let state = match row.get::<_, String>(4)?.as_str() {
        "waiting" => RemoteRunState::Waiting,
        "abandoned" => RemoteRunState::Abandoned,
        _ => RemoteRunState::Settled,
    };
    let partial: String = row.get(5)?;
    Ok(RemoteRun {
        task_id: row.get(0)?,
        run_id: row.get(1)?,
        node_id: row.get(2)?,
        base_sha: row.get(3)?,
        state,
        partial_message_ids: serde_json::from_str(&partial).unwrap_or_default(),
        session_token_hash: row.get(6)?,
    })
}

fn select_runs(db: &Database, clause: &str, args: &[&str]) -> Result<Vec<RemoteRun>, String> {
    db.with_conn(|conn| {
        conn.prepare(&format!("SELECT {COLS} FROM orch_remote_runs WHERE {clause}"))
            .and_then(|mut stmt| {
                stmt.query_map(rusqlite::params_from_iter(args), row_to_run)?
                    .collect()
            })
            .map_err(|e| e.to_string())
    })
}

pub fn record_remote_run(
    db: &Database,
    task_id: &str,
    run_id: &str,
    node_id: &str,
    base_sha: &str,
    session_token_hash: Option<&str>,
) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO orch_remote_runs (task_id, run_id, node_id, base_sha, started_at, session_token_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![task_id, run_id, node_id, base_sha, now_rfc3339(), session_token_hash],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

/// why: a session or a reply with no worker run means a turn has run on this machine.
pub fn has_run_here(db: &Database, task_id: &str) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM acp_sessions WHERE chat_id = ?1)
                 OR (EXISTS(SELECT 1 FROM orch_task_messages
                            WHERE task_id = ?1 AND role = 'assistant')
                     AND NOT EXISTS(SELECT 1 FROM orch_remote_runs WHERE task_id = ?1))",
            params![task_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
    })
}

pub fn get_remote_run(db: &Database, task_id: &str, run_id: &str) -> Result<Option<RemoteRun>, String> {
    Ok(select_runs(db, "task_id = ?1 AND run_id = ?2", &[task_id, run_id])?.pop())
}

pub fn unsettled_remote_runs_on(db: &Database, node_id: &str) -> Result<Vec<RemoteRun>, String> {
    select_runs(db, "node_id = ?1 AND state != 'settled'", &[node_id])
}

pub fn set_remote_run_state(
    db: &Database,
    task_id: &str,
    run_id: &str,
    state: RemoteRunState,
) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_remote_runs SET state = ?3 WHERE task_id = ?1 AND run_id = ?2",
            params![task_id, run_id, state.as_str()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn abandon_remote_runs(db: &Database, task_id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_remote_runs SET state = 'abandoned' WHERE task_id = ?1 AND state = 'waiting'",
            params![task_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn add_remote_run_partial(
    db: &Database,
    task_id: &str,
    run_id: &str,
    message_id: &str,
) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_remote_runs
             SET partial_message_ids_json = json_insert(partial_message_ids_json, '$[#]', ?3)
             WHERE task_id = ?1 AND run_id = ?2",
            params![task_id, run_id, message_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

/// why: a stopped, cancelled, merged or moved thread no longer wants its old run's result.
pub fn is_run_awaited(db: &Database, run: &RemoteRun) -> Result<bool, String> {
    if run.state != RemoteRunState::Waiting {
        return Ok(false);
    }
    Ok(get_task(db, &run.task_id)?.is_some_and(|task| {
        !matches!(
            task.status,
            OrchTaskStatus::Cancelled | OrchTaskStatus::Paused | OrchTaskStatus::Failed
        ) && task.merged_at.is_none()
            && task.node_id.as_deref() == Some(run.node_id.as_str())
    }))
}

pub fn awaited_run_for_task(db: &Database, task_id: &str) -> Result<Option<RemoteRun>, String> {
    for run in select_runs(db, "task_id = ?1 AND state = 'waiting'", &[task_id])? {
        if is_run_awaited(db, &run)? {
            return Ok(Some(run));
        }
    }
    Ok(None)
}
