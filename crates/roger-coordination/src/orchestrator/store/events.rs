use super::now_rfc3339;
use super::super::plan_change_summary::ChangeSummary;
use super::super::types::{OrchActivitySummary, OrchEventRecord};
use crate::db::Database;
use rusqlite::{params, OptionalExtension, Row};
use serde_json::Value;
use uuid::Uuid;

fn row_to_event(r: &Row<'_>) -> rusqlite::Result<OrchEventRecord> {
    let payload_json: String = r.get(3)?;
    Ok(OrchEventRecord {
        id: r.get(0)?,
        event_type: r.get(1)?,
        task_id: r.get(2)?,
        payload: serde_json::from_str(&payload_json).unwrap_or(Value::Null),
        created_at: r.get(4)?,
    })
}


pub fn record_event(
    db: &Database,
    event_type: &str,
    task_id: Option<&str>,
    payload: &Value,
) -> Result<OrchEventRecord, String> {
    let id = format!("oevt_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let payload_json = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_events (id, event_type, task_id, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, event_type, task_id, payload_json, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    Ok(OrchEventRecord {
        id,
        event_type: event_type.to_string(),
        task_id: task_id.map(str::to_string),
        payload: payload.clone(),
        created_at: now,
    })
}


/// What the event log still knows about a thread whose row is gone.
pub struct ThreadHistory {
    pub title: Option<String>,
    pub merged: bool,
    pub last_event_at: String,
}


/// Reads the serialised [`OrchEvent`]s, so that threads deleted before `task_deleted` existed
/// are found too.
pub fn get_thread_history(db: &Database, task_id: &str) -> Result<Option<ThreadHistory>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "WITH events AS (
                 SELECT rowid AS seq, created_at,
                        COALESCE(
                            json_extract(payload_json, '$.task.title'),
                            json_extract(payload_json, '$.title'),
                            json_extract(payload_json, '$.task_title')
                        ) AS title,
                        event_type = 'task_merge_completed'
                            OR json_extract(payload_json, '$.task.merged_at') IS NOT NULL
                            OR COALESCE(json_extract(payload_json, '$.merged'), 0) AS merged
                 FROM orch_events WHERE task_id = ?1
             )
             SELECT (SELECT title FROM events WHERE title IS NOT NULL
                     ORDER BY created_at DESC, seq DESC LIMIT 1),
                    MAX(merged),
                    MAX(created_at)
             FROM events",
            params![task_id],
            |row| {
                let Some(last_event_at) = row.get::<_, Option<String>>(2)? else {
                    return Ok(None);
                };
                Ok(Some(ThreadHistory {
                    title: row.get(0)?,
                    merged: row.get(1)?,
                    last_event_at,
                }))
            },
        )
        .map_err(|e| e.to_string())
    })
}


pub fn list_events(db: &Database, limit: usize) -> Result<Vec<OrchEventRecord>, String> {
    let lim = limit.clamp(1, 500) as i64;
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, event_type, task_id, payload_json, created_at
                 FROM orch_events ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![lim], row_to_event)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn list_task_events(
    db: &Database,
    task_id: &str,
    event_types: &[&str],
    limit: usize,
) -> Result<Vec<OrchEventRecord>, String> {
    let wanted = serde_json::to_string(event_types).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, event_type, task_id, payload_json, created_at
                 FROM orch_events
                 WHERE task_id = ?1 AND event_type IN (SELECT value FROM json_each(?2))
                 ORDER BY created_at DESC, rowid DESC LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![task_id, wanted, limit as i64], row_to_event)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn has_cached_activity_summary(
    db: &Database,
    task_id: &str,
    fingerprint: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM orch_activity_summaries
                 WHERE task_id = ?1 AND fingerprint = ?2
                 LIMIT 1",
                params![task_id, fingerprint],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(found.is_some())
    })
}


pub fn get_cached_activity_summary(
    db: &Database,
    task_id: &str,
    fingerprint: &str,
) -> Result<Option<OrchActivitySummary>, String> {
    db.with_conn(|conn| {
        let raw: Option<String> = conn
            .query_row(
                "SELECT summary_json FROM orch_activity_summaries
                 WHERE task_id = ?1 AND fingerprint = ?2",
                params![task_id, fingerprint],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match raw {
            Some(json_str) => match serde_json::from_str::<OrchActivitySummary>(&json_str) {
                Ok(mut summary) => {
                    summary.cached = true;
                    Ok(Some(summary))
                }
                Err(_) => Ok(None),
            },
            None => Ok(None),
        }
    })
}


pub fn upsert_cached_activity_summary(
    db: &Database,
    summary: &OrchActivitySummary,
) -> Result<(), String> {
    let mut to_store = summary.clone();
    to_store.cached = false;
    let json_str = serde_json::to_string(&to_store).map_err(|e| e.to_string())?;
    let now = now_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_activity_summaries (task_id, fingerprint, summary_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(task_id) DO UPDATE SET
                fingerprint = excluded.fingerprint,
                summary_json = excluded.summary_json,
                updated_at = excluded.updated_at",
            params![summary.task_id, summary.fingerprint, json_str, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}


pub fn get_plan_change_summary(
    db: &Database,
    artifact_id: &str,
    changes_hash: &str,
) -> Result<Option<ChangeSummary>, String> {
    db.with_conn(|conn| {
        let raw: Option<String> = conn
            .query_row(
                "SELECT summary_json FROM orch_plan_change_summaries
                 WHERE artifact_id = ?1 AND changes_hash = ?2",
                params![artifact_id, changes_hash],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        raw.map(|json_str| {
            serde_json::from_str::<ChangeSummary>(&json_str)
                .map(|summary| ChangeSummary {
                    cached: true,
                    ..summary
                })
                .map_err(|e| format!("corrupt plan change summary: {e}"))
        })
        .transpose()
    })
}


pub fn upsert_plan_change_summary(
    db: &Database,
    artifact_id: &str,
    changes_hash: &str,
    summary: &ChangeSummary,
) -> Result<(), String> {
    let json_str = serde_json::to_string(summary).map_err(|e| e.to_string())?;
    let now = now_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_plan_change_summaries (artifact_id, changes_hash, summary_json, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(artifact_id, changes_hash) DO UPDATE SET
                summary_json = excluded.summary_json,
                created_at = excluded.created_at",
            params![artifact_id, changes_hash, json_str, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

