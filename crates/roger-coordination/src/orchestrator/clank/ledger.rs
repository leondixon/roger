use super::{ClankMode, ClankSlice, ClankSliceSpec, ClankSliceState};
use crate::db::Database;
use crate::orchestrator::store::now_rfc3339;
use roger_protocol::RoutingSlot;
use rusqlite::{params, Connection, Row};
use std::collections::HashSet;

const SLICE_COLS: &str = "lead_task_id, key, position, title, prompt, work_type, owns_json, depends_on_json, checks_json, state, attempt, slot, task_id, last_error, stray_files_json, created_at, updated_at";

fn json_list(raw: &str, column: &str) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, format!("{column}: {e}").into())
    })
}

fn to_json(values: &[String]) -> Result<String, String> {
    serde_json::to_string(values).map_err(|e| e.to_string())
}

fn row_to_slice(r: &Row<'_>) -> rusqlite::Result<ClankSlice> {
    let state_raw: String = r.get(9)?;
    let slot_raw: String = r.get(11)?;
    let invalid = |what: &str, raw: &str| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, format!("invalid {what} '{raw}'").into())
    };
    Ok(ClankSlice {
        lead_task_id: r.get(0)?,
        key: r.get(1)?,
        position: r.get(2)?,
        title: r.get(3)?,
        prompt: r.get(4)?,
        work_type: r.get(5)?,
        owns: json_list(&r.get::<_, String>(6)?, "owns_json")?,
        depends_on: json_list(&r.get::<_, String>(7)?, "depends_on_json")?,
        checks: json_list(&r.get::<_, String>(8)?, "checks_json")?,
        state: ClankSliceState::parse(&state_raw).map_err(|_| invalid("slice state", &state_raw))?,
        attempt: r.get(10)?,
        slot: RoutingSlot::parse(&slot_raw).ok_or_else(|| invalid("slot", &slot_raw))?,
        task_id: r.get(12)?,
        last_error: r.get(13)?,
        stray_files: json_list(&r.get::<_, String>(14)?, "stray_files_json")?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

fn list_with(conn: &Connection, lead_task_id: &str) -> Result<Vec<ClankSlice>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {SLICE_COLS} FROM orch_clank_slices WHERE lead_task_id = ?1 ORDER BY position ASC"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![lead_task_id], row_to_slice)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

pub fn insert_plan(
    db: &Database,
    lead_task_id: &str,
    specs: &[(ClankSliceSpec, RoutingSlot)],
) -> Result<Vec<ClankSlice>, String> {
    let now = now_rfc3339();
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let unsettled: Vec<String> = list_with(&tx, lead_task_id)?
            .into_iter()
            .filter(|s| !s.state.is_settled())
            .map(|s| s.key)
            .collect();
        if !unsettled.is_empty() {
            return Err(format!(
                "Task {lead_task_id} already has unfinished Clank slices ({}); finish or cancel them before planning again.",
                unsettled.join(", ")
            ));
        }
        tx.execute("DELETE FROM orch_clank_slices WHERE lead_task_id = ?1", params![lead_task_id])
            .map_err(|e| e.to_string())?;
        let mut slices = Vec::with_capacity(specs.len());
        for (index, (spec, slot)) in specs.iter().enumerate() {
            let slice = ClankSlice {
                lead_task_id: lead_task_id.to_string(),
                key: spec.key.clone(),
                position: index as u32,
                title: spec.title.clone(),
                prompt: spec.prompt.clone(),
                work_type: spec.work_type.clone(),
                owns: spec.owns.clone(),
                depends_on: spec.depends_on.clone(),
                checks: spec.checks.clone(),
                state: ClankSliceState::Waiting,
                attempt: 0,
                slot: *slot,
                task_id: None,
                last_error: None,
                stray_files: Vec::new(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            tx.execute(
                &format!("INSERT INTO orch_clank_slices ({SLICE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)"),
                params![
                    slice.lead_task_id,
                    slice.key,
                    slice.position,
                    slice.title,
                    slice.prompt,
                    slice.work_type,
                    to_json(&slice.owns)?,
                    to_json(&slice.depends_on)?,
                    to_json(&slice.checks)?,
                    slice.state.as_str(),
                    slice.attempt,
                    slice.slot.as_str(),
                    slice.task_id,
                    slice.last_error,
                    to_json(&slice.stray_files)?,
                    slice.created_at,
                    slice.updated_at,
                ],
            )
            .map_err(|e| format!("insert Clank slice '{}': {e}", slice.key))?;
            slices.push(slice);
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(slices)
    })
}

pub fn list(db: &Database, lead_task_id: &str) -> Result<Vec<ClankSlice>, String> {
    db.with_conn(|conn| list_with(conn, lead_task_id))
}

pub fn get_by_task(db: &Database, task_id: &str) -> Result<Option<ClankSlice>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!("SELECT {SLICE_COLS} FROM orch_clank_slices WHERE task_id = ?1 LIMIT 1"))
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![task_id], row_to_slice)
            .map_err(|e| e.to_string())?;
        rows.next().transpose().map_err(|e| e.to_string())
    })
}

pub fn save(db: &Database, slice: &ClankSlice) -> Result<(), String> {
    let stray = to_json(&slice.stray_files)?;
    let now = now_rfc3339();
    db.with_conn(|conn| {
        let changed = conn
            .execute(
                "UPDATE orch_clank_slices
                 SET state = ?3, attempt = ?4, slot = ?5, task_id = ?6, last_error = ?7, stray_files_json = ?8, prompt = ?9, updated_at = ?10
                 WHERE lead_task_id = ?1 AND key = ?2",
                params![
                    slice.lead_task_id,
                    slice.key,
                    slice.state.as_str(),
                    slice.attempt,
                    slice.slot.as_str(),
                    slice.task_id,
                    slice.last_error,
                    stray,
                    slice.prompt,
                    now,
                ],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(format!(
                "Clank slice '{}' not found for task {}",
                slice.key, slice.lead_task_id
            ));
        }
        Ok(())
    })
}

fn transition_allowed(from: ClankSliceState, to: ClankSliceState) -> bool {
    use ClankSliceState::*;
    matches!(
        (from, to),
        (Waiting, Running | Cancelled)
            | (Running, Merging | Waiting | HandedBack | Cancelled)
            | (Merging, Merged | Waiting | HandedBack)
    )
}

pub fn move_to(
    db: &Database,
    lead_task_id: &str,
    key: &str,
    from: ClankSliceState,
    to: ClankSliceState,
) -> Result<bool, String> {
    if !transition_allowed(from, to) {
        return Err(format!(
            "Clank slice '{key}' cannot move from {} to {}",
            from.as_str(),
            to.as_str()
        ));
    }
    let now = now_rfc3339();
    db.with_conn(|conn| {
        let changed = conn
            .execute(
                "UPDATE orch_clank_slices SET state = ?4, updated_at = ?5
                 WHERE lead_task_id = ?1 AND key = ?2 AND state = ?3",
                params![lead_task_id, key, from.as_str(), to.as_str(), now],
            )
            .map_err(|e| e.to_string())?;
        Ok(changed > 0)
    })
}

pub fn ready(db: &Database, lead_task_id: &str) -> Result<Vec<ClankSlice>, String> {
    let slices = list(db, lead_task_id)?;
    let merged: HashSet<&str> = slices
        .iter()
        .filter(|s| s.state == ClankSliceState::Merged)
        .map(|s| s.key.as_str())
        .collect();
    Ok(slices
        .iter()
        .filter(|s| {
            s.state == ClankSliceState::Waiting
                && s.depends_on.iter().all(|d| merged.contains(d.as_str()))
        })
        .cloned()
        .collect())
}

pub fn set_mode(db: &Database, task_id: &str, mode: ClankMode) -> Result<(), String> {
    db.with_conn(|conn| {
        let changed = conn
            .execute(
                "UPDATE orch_tasks SET clank_mode = ?2 WHERE id = ?1",
                params![task_id, mode.as_str()],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(format!("Task {task_id} not found"));
        }
        Ok(())
    })
}
