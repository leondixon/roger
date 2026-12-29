use super::{now_rfc3339, opt_trimmed, THREAD_PROPOSAL_ID_PREFIX};
use super::super::types::{
    cap_text, OrchThreadProposal, ThreadProposalDeliveryOutcome, ThreadProposalKind,
    ThreadProposalStatus,
};
use roger_protocol::{RoutingSlot, ThreadProposalBlocker};
use crate::db::Database;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

const MAX_PROPOSAL_TITLE_CHARS: usize = 120;
const MAX_PROPOSAL_PROMPT_CHARS: usize = 8_000;

const THREAD_PROPOSAL_COLS: &str = "id, chat_kind, chat_id, message_id, kind, title, prompt, project_id, work_type, routing_slot, work_key, requested_node_id, target_task_id, delivery_outcome, status, spawned_task_id, position, created_at, updated_at, blocked_by_json";

fn parse_kind(raw: &str) -> ThreadProposalKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "send_message" => ThreadProposalKind::SendMessage,
        _ => ThreadProposalKind::NewThread,
    }
}

fn parse_delivery_outcome(raw: &str) -> Option<ThreadProposalDeliveryOutcome> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "started" => Some(ThreadProposalDeliveryOutcome::Started),
        "queued" => Some(ThreadProposalDeliveryOutcome::Queued),
        _ => None,
    }
}

fn parse_status(raw: &str) -> ThreadProposalStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "started" => ThreadProposalStatus::Started,
        "dismissed" => ThreadProposalStatus::Dismissed,
        _ => ThreadProposalStatus::Pending,
    }
}

fn row_to_thread_proposal(r: &Row<'_>) -> rusqlite::Result<OrchThreadProposal> {
    let kind_raw: String = r.get(4)?;
    let routing_slot_raw: Option<String> = r.get(9)?;
    let delivery_raw: Option<String> = r.get(13)?;
    let status_raw: String = r.get(14)?;
    Ok(OrchThreadProposal {
        id: r.get(0)?,
        chat_kind: r.get(1)?,
        chat_id: r.get(2)?,
        message_id: r.get(3)?,
        kind: parse_kind(&kind_raw),
        title: r.get(5)?,
        prompt: r.get(6)?,
        project_id: r.get(7)?,
        work_type: r.get(8)?,
        routing_slot: routing_slot_raw
            .as_deref()
            .and_then(RoutingSlot::parse)
            .filter(|s| s.is_worker_slot()),
        work_key: r.get(10)?,
        requested_node_id: r.get(11)?,
        target_task_id: r.get(12)?,
        delivery_outcome: delivery_raw.as_deref().and_then(parse_delivery_outcome),
        status: parse_status(&status_raw),
        spawned_task_id: r.get(15)?,
        position: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
        blocked_by: r
            .get::<_, Option<String>>(19)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(19, rusqlite::types::Type::Text, e.into())
            })?
            .unwrap_or_default(),
    })
}

pub struct CreateThreadProposalParams<'a> {
    pub chat_kind: &'a str,
    pub chat_id: &'a str,
    pub message_id: &'a str,
    pub kind: ThreadProposalKind,
    pub title: &'a str,
    pub prompt: &'a str,
    pub project_id: Option<&'a str>,
    pub work_type: &'a str,
    pub routing_slot: Option<RoutingSlot>,
    pub work_key: Option<&'a str>,
    pub requested_node_id: Option<&'a str>,
    pub target_task_id: Option<&'a str>,
    pub position: Option<i64>,
    pub blocked_by: &'a [ThreadProposalBlocker],
}

pub fn create_thread_proposal(
    db: &Database,
    p: CreateThreadProposalParams<'_>,
) -> Result<OrchThreadProposal, String> {
    let id = format!("{THREAD_PROPOSAL_ID_PREFIX}{}", Uuid::new_v4());
    let now = now_rfc3339();
    let kind = p.kind.as_str();
    let title = cap_text(p.title, MAX_PROPOSAL_TITLE_CHARS);
    let prompt = cap_text(p.prompt, MAX_PROPOSAL_PROMPT_CHARS);
    let project_id = opt_trimmed(p.project_id);
    let work_type = opt_trimmed(Some(p.work_type)).unwrap_or_else(|| "bounded_feature".to_string());
    let routing_slot = p
        .routing_slot
        .filter(|s| s.is_worker_slot())
        .map(RoutingSlot::as_str);
    let work_key = opt_trimmed(p.work_key);
    let requested_node_id = opt_trimmed(p.requested_node_id);
    let target_task_id = opt_trimmed(p.target_task_id);
    db.with_conn(|conn| {
        if let Some(pos) = p.position {
            conn.execute(
                "INSERT INTO orch_thread_proposals (id, chat_kind, chat_id, message_id, kind, title, prompt, project_id, work_type, routing_slot, work_key, requested_node_id, target_task_id, delivery_outcome, status, spawned_task_id, position, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, 'pending', NULL, ?14, ?15, ?15)",
                params![
                    id,
                    p.chat_kind,
                    p.chat_id,
                    p.message_id,
                    kind,
                    title,
                    prompt,
                    project_id,
                    work_type,
                    routing_slot,
                    work_key,
                    requested_node_id,
                    target_task_id,
                    pos,
                    now
                ],
            )
            .map_err(|e| format!("insert thread proposal: {e}"))?;
        } else {
            conn.execute(
                "INSERT INTO orch_thread_proposals (id, chat_kind, chat_id, message_id, kind, title, prompt, project_id, work_type, routing_slot, work_key, requested_node_id, target_task_id, delivery_outcome, status, spawned_task_id, position, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, 'pending', NULL,
                         (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_thread_proposals WHERE chat_kind = ?2 AND chat_id = ?3 AND message_id = ?4),
                         ?14, ?14)",
                params![
                    id,
                    p.chat_kind,
                    p.chat_id,
                    p.message_id,
                    kind,
                    title,
                    prompt,
                    project_id,
                    work_type,
                    routing_slot,
                    work_key,
                    requested_node_id,
                    target_task_id,
                    now
                ],
            )
            .map_err(|e| format!("insert thread proposal: {e}"))?;
        }
        set_blocked_by(conn, &id, p.blocked_by)?;
        Ok(())
    })?;
    get_thread_proposal(db, &id)?.ok_or_else(|| "Failed to load created thread proposal".to_string())
}

fn set_blocked_by(
    conn: &rusqlite::Connection,
    id: &str,
    blockers: &[ThreadProposalBlocker],
) -> Result<(), String> {
    let raw = (!blockers.is_empty())
        .then(|| serde_json::to_string(blockers))
        .transpose()
        .map_err(|e| format!("encode thread proposal blockers: {e}"))?;
    conn.execute(
        "UPDATE orch_thread_proposals SET blocked_by_json = ?2 WHERE id = ?1",
        params![id, raw],
    )
    .map(|_| ())
    .map_err(|e| format!("store thread proposal blockers: {e}"))
}

pub fn get_thread_proposal(db: &Database, id: &str) -> Result<Option<OrchThreadProposal>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {THREAD_PROPOSAL_COLS} FROM orch_thread_proposals WHERE id = ?1"),
            params![id],
            row_to_thread_proposal,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}

pub fn list_thread_proposals_for_chat(
    db: &Database,
    chat_kind: &str,
    chat_id: &str,
) -> Result<Vec<OrchThreadProposal>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {THREAD_PROPOSAL_COLS} FROM orch_thread_proposals
                 WHERE chat_kind = ?1 AND chat_id = ?2
                 ORDER BY position ASC, created_at ASC, rowid ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![chat_kind, chat_id], row_to_thread_proposal)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}

#[derive(Default)]
pub struct UpdateThreadProposalParams<'a> {
    pub title: Option<&'a str>,
    pub prompt: Option<&'a str>,
    pub project_id: Option<Option<&'a str>>,
    pub work_type: Option<&'a str>,
    pub routing_slot: Option<Option<RoutingSlot>>,
    pub work_key: Option<Option<&'a str>>,
    pub requested_node_id: Option<Option<&'a str>>,
    pub blocked_by: Option<&'a [ThreadProposalBlocker]>,
}

pub fn update_thread_proposal(
    db: &Database,
    id: &str,
    p: UpdateThreadProposalParams<'_>,
) -> Result<Option<OrchThreadProposal>, String> {
    let Some(existing) = get_thread_proposal(db, id)? else {
        return Ok(None);
    };
    let next_title = match p.title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => cap_text(t, MAX_PROPOSAL_TITLE_CHARS),
        None => existing.title,
    };
    let next_prompt = match p.prompt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => cap_text(p, MAX_PROPOSAL_PROMPT_CHARS),
        None => existing.prompt,
    };
    let next_project_id = match p.project_id {
        Some(p) => opt_trimmed(p),
        None => existing.project_id,
    };
    let next_work_type = match p.work_type.map(str::trim).filter(|s| !s.is_empty()) {
        Some(w) => w.to_string(),
        None => existing.work_type,
    };
    let next_routing_slot = match p.routing_slot {
        Some(slot) => slot.filter(|s| s.is_worker_slot()).map(RoutingSlot::as_str),
        None => existing.routing_slot.map(RoutingSlot::as_str),
    };
    let next_work_key = match p.work_key {
        Some(k) => opt_trimmed(k),
        None => existing.work_key,
    };
    let next_requested_node_id = match p.requested_node_id {
        Some(n) => opt_trimmed(n),
        None => existing.requested_node_id,
    };
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_thread_proposals
             SET title = ?2, prompt = ?3, project_id = ?4, work_type = ?5, routing_slot = ?6, work_key = ?7, requested_node_id = ?8, updated_at = ?9
             WHERE id = ?1",
            params![
                id,
                next_title,
                next_prompt,
                next_project_id,
                next_work_type,
                next_routing_slot,
                next_work_key,
                next_requested_node_id,
                now_rfc3339()
            ],
        )
        .map_err(|e| format!("update thread proposal: {e}"))
    })?;
    if let Some(blockers) = p.blocked_by {
        db.with_conn(|conn| set_blocked_by(conn, id, blockers))?;
    }
    if updated == 0 {
        return Ok(None);
    }
    get_thread_proposal(db, id)
}

pub fn claim_thread_proposal_for_start(
    db: &Database,
    id: &str,
) -> Result<Option<OrchThreadProposal>, String> {
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_thread_proposals
             SET status = 'started', updated_at = ?2
             WHERE id = ?1 AND status = 'pending'",
            params![id, now_rfc3339()],
        )
        .map_err(|e| format!("claim thread proposal for start: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_thread_proposal(db, id)
}

pub fn complete_thread_proposal_start(
    db: &Database,
    id: &str,
    spawned_task_id: &str,
) -> Result<Option<OrchThreadProposal>, String> {
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_thread_proposals
             SET status = 'started', spawned_task_id = ?2, updated_at = ?3
             WHERE id = ?1",
            params![id, spawned_task_id, now_rfc3339()],
        )
        .map_err(|e| format!("complete thread proposal start: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_thread_proposal(db, id)
}

pub fn complete_thread_proposal_send(
    db: &Database,
    id: &str,
    delivery_outcome: ThreadProposalDeliveryOutcome,
) -> Result<Option<OrchThreadProposal>, String> {
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_thread_proposals
             SET status = 'started', delivery_outcome = ?2, updated_at = ?3
             WHERE id = ?1",
            params![id, delivery_outcome.as_str(), now_rfc3339()],
        )
        .map_err(|e| format!("complete thread proposal send: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_thread_proposal(db, id)
}

pub fn release_thread_proposal_start_claim(db: &Database, id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_thread_proposals
             SET status = 'pending', spawned_task_id = NULL, delivery_outcome = NULL, updated_at = ?2
             WHERE id = ?1 AND status = 'started' AND spawned_task_id IS NULL AND delivery_outcome IS NULL",
            params![id, now_rfc3339()],
        )
        .map(|_| ())
        .map_err(|e| format!("release thread proposal start claim: {e}"))
    })
}

pub enum DismissProposalError {
    NotFound,
    AlreadyStarted,
    Storage(String),
}

pub fn set_thread_proposal_dismissed(
    db: &Database,
    id: &str,
    dismissed: bool,
) -> Result<OrchThreadProposal, DismissProposalError> {
    let existing = get_thread_proposal(db, id)
        .map_err(DismissProposalError::Storage)?
        .ok_or(DismissProposalError::NotFound)?;
    if existing.status == ThreadProposalStatus::Started {
        return Err(DismissProposalError::AlreadyStarted);
    }
    let next_status = if dismissed { "dismissed" } else { "pending" };
    let updated = db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE orch_thread_proposals
                 SET status = ?2, updated_at = ?3
                 WHERE id = ?1 AND status != 'started'",
                params![id, next_status, now_rfc3339()],
            )
            .map_err(|e| format!("set thread proposal dismissed: {e}"))
        })
        .map_err(DismissProposalError::Storage)?;
    if updated == 0 {
        return Err(DismissProposalError::AlreadyStarted);
    }
    get_thread_proposal(db, id)
        .map_err(DismissProposalError::Storage)?
        .ok_or(DismissProposalError::NotFound)
}
