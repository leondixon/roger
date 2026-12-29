use super::super::types::{cap_text, OrchRoutingFeedback, RoutingSlot};
use super::{now_rfc3339, opt_trimmed, MAX_TITLE_CHARS};
use crate::db::Database;
use rusqlite::{params, Row};
use uuid::Uuid;

const ROUTING_FEEDBACK_COLS: &str = "id, task_id, task_title, prompt_snippet, project_id, project_name, actual_agent_id, actual_model, actual_slot, actual_base_slot, actual_work_type, expected_agent_id, expected_model, expected_slot, expected_work_type, reason, created_at, index_decision_id, index_outcome";

fn row_to_routing_feedback(r: &Row<'_>) -> rusqlite::Result<OrchRoutingFeedback> {
    let actual_slot_raw: Option<String> = r.get(8)?;
    let actual_base_slot_raw: Option<String> = r.get(9)?;
    let expected_slot_raw: Option<String> = r.get(13)?;
    Ok(OrchRoutingFeedback {
        id: r.get(0)?,
        task_id: r.get(1)?,
        task_title: r.get(2)?,
        prompt_snippet: r.get(3)?,
        project_id: r.get(4)?,
        project_name: r.get(5)?,
        actual_agent_id: r.get(6)?,
        actual_model: r.get(7)?,
        actual_slot: actual_slot_raw.as_deref().and_then(RoutingSlot::parse),
        actual_base_slot: actual_base_slot_raw.as_deref().and_then(RoutingSlot::parse),
        actual_work_type: r.get(10)?,
        expected_agent_id: r.get(11)?,
        expected_model: r.get(12)?,
        expected_slot: expected_slot_raw.as_deref().and_then(RoutingSlot::parse),
        expected_work_type: r.get(14)?,
        reason: r.get(15)?,
        created_at: r.get(16)?,
        index_decision_id: r.get(17)?,
        index_outcome: r.get(18)?,
    })
}

#[derive(Debug, Clone, Default)]
pub struct CreateOrchRoutingFeedbackParams {
    pub task_id: Option<String>,
    pub task_title: String,
    pub prompt_snippet: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub actual_agent_id: String,
    pub actual_model: String,
    pub actual_slot: Option<RoutingSlot>,
    pub actual_base_slot: Option<RoutingSlot>,
    pub actual_work_type: Option<String>,
    pub expected_agent_id: Option<String>,
    pub expected_model: Option<String>,
    pub expected_slot: Option<RoutingSlot>,
    pub expected_work_type: Option<String>,
    pub reason: String,
}

pub fn create_routing_feedback(
    db: &Database,
    p: CreateOrchRoutingFeedbackParams,
) -> Result<OrchRoutingFeedback, String> {
    let task_title = cap_text(&p.task_title, MAX_TITLE_CHARS);
    if task_title.is_empty() {
        return Err("task_title cannot be empty".to_string());
    }
    let prompt_snippet = cap_text(&p.prompt_snippet, 600);
    let task_id = opt_trimmed(p.task_id.as_deref());
    let project_id = opt_trimmed(p.project_id.as_deref());
    let project_name = opt_trimmed(p.project_name.as_deref()).map(|s| cap_text(&s, 120));
    let actual_agent_id = {
        let t = p.actual_agent_id.trim();
        if t.is_empty() {
            "claude".to_string()
        } else {
            cap_text(t, 64)
        }
    };
    let actual_model = cap_text(&p.actual_model, 160);
    let actual_slot = p.actual_slot;
    let actual_base_slot = p.actual_base_slot;
    let actual_work_type = opt_trimmed(p.actual_work_type.as_deref()).map(|s| cap_text(&s, 64));
    let expected_agent_id = opt_trimmed(p.expected_agent_id.as_deref()).map(|s| cap_text(&s, 64));
    let expected_model = opt_trimmed(p.expected_model.as_deref()).map(|s| cap_text(&s, 160));
    let expected_slot = p.expected_slot;
    let expected_work_type =
        opt_trimmed(p.expected_work_type.as_deref()).map(|s| cap_text(&s, 64));
    let reason = cap_text(&p.reason, 600);
    let id = format!("rfb_{}", Uuid::new_v4());
    let now = now_rfc3339();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_routing_feedback (id, task_id, task_title, prompt_snippet, project_id, project_name, actual_agent_id, actual_model, actual_slot, actual_base_slot, actual_work_type, expected_agent_id, expected_model, expected_slot, expected_work_type, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                id,
                task_id,
                task_title,
                prompt_snippet,
                project_id,
                project_name,
                actual_agent_id,
                actual_model,
                actual_slot.map(|s| s.as_str()),
                actual_base_slot.map(|s| s.as_str()),
                actual_work_type,
                expected_agent_id,
                expected_model,
                expected_slot.map(|s| s.as_str()),
                expected_work_type,
                reason,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    Ok(OrchRoutingFeedback {
        id,
        task_id,
        task_title,
        prompt_snippet,
        project_id,
        project_name,
        actual_agent_id,
        actual_model,
        actual_slot,
        actual_base_slot,
        actual_work_type,
        expected_agent_id,
        expected_model,
        expected_slot,
        expected_work_type,
        reason,
        created_at: now,
        index_decision_id: None,
        index_outcome: None,
    })
}

pub fn list_routing_feedback(
    db: &Database,
    limit: Option<usize>,
) -> Result<Vec<OrchRoutingFeedback>, String> {
    db.with_conn(|conn| {
        let sql = match limit {
            Some(lim) => format!(
                "SELECT {ROUTING_FEEDBACK_COLS} FROM orch_routing_feedback ORDER BY created_at DESC, rowid DESC LIMIT {}",
                lim.clamp(1, 500)
            ),
            None => format!(
                "SELECT {ROUTING_FEEDBACK_COLS} FROM orch_routing_feedback ORDER BY created_at DESC, rowid DESC"
            ),
        };
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_routing_feedback)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn delete_routing_feedback(db: &Database, id: &str) -> Result<bool, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute("DELETE FROM orch_routing_feedback WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })
}

pub fn update_routing_feedback_index_status(
    db: &Database,
    id: &str,
    decision_id: Option<&str>,
    outcome: Option<&str>,
) -> Result<bool, String> {
    let decision_id = opt_trimmed(decision_id);
    let outcome = opt_trimmed(outcome);
    db.with_conn(|conn| {
        let affected = conn
            .execute(
                "UPDATE orch_routing_feedback SET index_decision_id = ?2, index_outcome = ?3 WHERE id = ?1",
                params![id, decision_id, outcome],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })
}

pub fn update_routing_feedback_outcome_by_decision(
    db: &Database,
    decision_id: &str,
    outcome: &str,
) -> Result<usize, String> {
    let outcome = outcome.trim();
    db.with_conn(|conn| {
        let affected = conn
            .execute(
                "UPDATE orch_routing_feedback SET index_outcome = ?2 WHERE index_decision_id = ?1",
                params![decision_id, outcome],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected)
    })
}

pub fn clear_routing_feedback(db: &Database) -> Result<usize, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute("DELETE FROM orch_routing_feedback", [])
            .map_err(|e| e.to_string())?;
        Ok(affected)
    })
}
