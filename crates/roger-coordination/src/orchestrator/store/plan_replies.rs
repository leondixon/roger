use super::{now_rfc3339, PLAN_REPLY_ID_PREFIX};
use super::super::types::{OrchPlanChange, OrchPlanReply, OrchPlanReplyQuote};
use crate::db::Database;
use crate::orchestrator::update_hold::HUB_UPDATE_WAIT_REASON;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

const PLAN_REPLY_COLS: &str = "id, decision_id, task_id, kind, title, quotes_json, status, working, error, proposed_change_json, position, created_at, updated_at";


fn row_to_plan_reply(r: &Row<'_>) -> rusqlite::Result<OrchPlanReply> {
    let quotes_json: String = r.get(5)?;
    let change_json: Option<String> = r.get(9)?;
    Ok(OrchPlanReply {
        id: r.get(0)?,
        decision_id: r.get(1)?,
        task_id: r.get(2)?,
        kind: r.get(3)?,
        title: r.get(4)?,
        quotes: serde_json::from_str(&quotes_json).unwrap_or_default(),
        status: r.get(6)?,
        working: r.get(7)?,
        error: r.get(8)?,
        proposed_change: change_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        position: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
        messages: Vec::new(),
    })
}


pub struct CreateOrchPlanReplyParams<'a> {
    pub decision_id: &'a str,
    pub task_id: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub quotes: &'a [OrchPlanReplyQuote],
    pub status: &'a str,
    pub working: bool,
}


pub fn create_plan_reply(
    db: &Database,
    p: CreateOrchPlanReplyParams<'_>,
) -> Result<String, String> {
    let id = format!("{PLAN_REPLY_ID_PREFIX}{}", Uuid::new_v4());
    let now = now_rfc3339();
    let quotes_json = serde_json::to_string(p.quotes).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_plan_replies (id, decision_id, task_id, kind, title, quotes_json, status, working, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_plan_replies WHERE decision_id = ?2),
                     ?9, ?9)",
            params![id, p.decision_id, p.task_id, p.kind, p.title, quotes_json, p.status, p.working, now],
        )
        .map_err(|e| format!("insert plan reply: {e}"))?;
        Ok(())
    })?;
    Ok(id)
}


pub fn get_plan_reply(db: &Database, id: &str) -> Result<Option<OrchPlanReply>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {PLAN_REPLY_COLS} FROM orch_plan_replies WHERE id = ?1"),
            params![id],
            row_to_plan_reply,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


fn query_plan_replies(
    db: &Database,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<OrchPlanReply>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PLAN_REPLY_COLS} FROM orch_plan_replies WHERE {filter} ORDER BY decision_id, position"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(args, row_to_plan_reply)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn list_plan_replies(db: &Database, decision_id: &str) -> Result<Vec<OrchPlanReply>, String> {
    query_plan_replies(db, "decision_id = ?1", params![decision_id])
}


pub fn list_task_plan_replies(db: &Database, task_id: &str) -> Result<Vec<OrchPlanReply>, String> {
    query_plan_replies(db, "task_id = ?1", params![task_id])
}


pub fn list_plan_replies_for_pending_tasks(db: &Database) -> Result<Vec<OrchPlanReply>, String> {
    query_plan_replies(
        db,
        "task_id IN (SELECT task_id FROM orch_decisions WHERE status = 'pending')",
        [],
    )
}


fn update_plan_reply(
    db: &Database,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.execute(sql, args)
            .map(|affected| affected > 0)
            .map_err(|e| format!("update plan reply: {e}"))
    })
}


/// Claims the reply for a new turn; false when it is closed or a turn is already running.
pub fn start_plan_reply_turn(db: &Database, id: &str) -> Result<bool, String> {
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET working = 1, error = NULL, updated_at = ?2
         WHERE id = ?1 AND status = 'open' AND working = 0",
        params![id, now_rfc3339()],
    )
}


pub fn set_plan_reply_held(db: &Database, id: &str, reason: Option<&str>) -> Result<bool, String> {
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET error = ?2, updated_at = ?3 WHERE id = ?1 AND working = 1",
        params![id, reason, now_rfc3339()],
    )
}

pub fn list_held_plan_replies(db: &Database) -> Result<Vec<OrchPlanReply>, String> {
    query_plan_replies(
        db,
        "working = 1 AND error = ?1",
        params![HUB_UPDATE_WAIT_REASON],
    )
}


/// `change` is `None` to keep the drafted change, `Some(None)` to withdraw it.
pub fn end_plan_reply_turn(
    db: &Database,
    id: &str,
    change: Option<Option<&OrchPlanChange>>,
    error: Option<&str>,
) -> Result<bool, String> {
    let replace = change.is_some();
    let change_json = change
        .flatten()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET working = 0, error = ?2, updated_at = ?3,
             proposed_change_json = CASE WHEN ?4 THEN ?5 ELSE proposed_change_json END
         WHERE id = ?1 AND status = 'open'",
        params![id, error, now_rfc3339(), replace, change_json],
    )
}


pub fn apply_plan_reply(db: &Database, id: &str) -> Result<bool, String> {
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET status = 'applied', error = NULL, updated_at = ?2
         WHERE id = ?1 AND status = 'open' AND working = 0 AND proposed_change_json IS NOT NULL",
        params![id, now_rfc3339()],
    )
}


pub fn dismiss_plan_reply(db: &Database, id: &str) -> Result<bool, String> {
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET status = 'dismissed', working = 0, error = NULL, updated_at = ?2
         WHERE id = ?1 AND status = 'open'",
        params![id, now_rfc3339()],
    )
}


pub fn reopen_plan_reply(db: &Database, id: &str, error: Option<&str>) -> Result<bool, String> {
    update_plan_reply(
        db,
        "UPDATE orch_plan_replies SET status = 'open', working = 0, error = ?2, updated_at = ?3
         WHERE id = ?1",
        params![id, error, now_rfc3339()],
    )
}


pub fn reset_interrupted_plan_replies(db: &Database) -> Result<usize, String> {
    db.with_conn(|conn| {
        let interrupted = conn
            .execute(
                "UPDATE orch_plan_replies
                 SET working = 0, error = 'Interrupted when Roger restarted. Try again.', updated_at = ?1
                 WHERE working = 1 AND error IS NOT ?2",
                params![now_rfc3339(), HUB_UPDATE_WAIT_REASON],
            )
            .map_err(|e| format!("reset interrupted plan replies: {e}"))?;
        // A restart between finishing the last reply and sending the update would otherwise
        // leave its change applied with nothing left to send it.
        conn.execute(
            "UPDATE orch_plan_replies SET status = 'open', updated_at = ?1
             WHERE kind = 'reply' AND status = 'applied'
               AND decision_id IN (SELECT id FROM orch_decisions WHERE status = 'pending')
               AND decision_id NOT IN (SELECT decision_id FROM orch_plan_replies WHERE status = 'open')",
            params![now_rfc3339()],
        )
        .map_err(|e| format!("reopen unsent plan replies: {e}"))?;
        Ok(interrupted)
    })
}

