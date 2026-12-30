use super::{
    list_thread_proposals_for_chat, now_rfc3339, opt_trimmed, ARTIFACT_SIDE_CHAT_ID_PREFIX,
    MAX_ARTIFACT_CONTENT_CHARS, PLAN_SIDE_CHAT_ID_PREFIX, STANDALONE_CHAT_ID_PREFIX,
};
use super::super::types::{
    cap_text, OrchArtifactSideChat, OrchArtifactSideChatEdit, OrchArtifactSideChatMessage,
    OrchDecisionQuestion, OrchPlanReplyQuote, OrchPlanSideChat, OrchPlanSideChatEdit,
    OrchSideChatQuote, OrchStandaloneChat, OrchStandaloneChatMessage,
};
use crate::db::Database;
use crate::orchestrator::update_hold::HUB_UPDATE_WAIT_REASON;
use crate::models::{AttachedContextItem, Attachment, ToolCallRecord};
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

const PLAN_SIDE_CHAT_COLS: &str = "id, decision_id, task_id, title, highlight_text, section_heading, question_id, quotes_json, status, working, error, settled, applied_live, base_spec_snapshot, model_override, draft_spec_markdown, draft_questions_json, edits_json, conflict_note, position, created_at, updated_at";


fn row_to_plan_side_chat(r: &Row<'_>) -> rusqlite::Result<OrchPlanSideChat> {
    let quotes_json: String = r.get(7)?;
    let working_int: i64 = r.get(9)?;
    let settled_int: i64 = r.get(11)?;
    let applied_live_int: i64 = r.get(12)?;
    let draft_questions_json: Option<String> = r.get(16)?;
    let edits_json: String = r.get(17)?;
    Ok(OrchPlanSideChat {
        id: r.get(0)?,
        decision_id: r.get(1)?,
        task_id: r.get(2)?,
        title: r.get(3)?,
        highlight_text: r.get(4)?,
        section_heading: r.get(5)?,
        question_id: r.get(6)?,
        quotes: serde_json::from_str(&quotes_json).unwrap_or_default(),
        status: r.get(8)?,
        working: working_int != 0,
        error: r.get(10)?,
        settled: settled_int != 0,
        applied_live: applied_live_int != 0,
        base_spec_snapshot: r.get(13)?,
        model_override: r.get(14)?,
        draft_spec_markdown: r.get(15)?,
        draft_questions: draft_questions_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        edits: serde_json::from_str(&edits_json).unwrap_or_default(),
        conflict_note: r.get(18)?,
        position: r.get(19)?,
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
        messages: Vec::new(),
    })
}


pub struct CreateOrchPlanSideChatParams<'a> {
    pub decision_id: &'a str,
    pub task_id: &'a str,
    pub title: &'a str,
    pub highlight_text: &'a str,
    pub section_heading: Option<&'a str>,
    pub question_id: Option<&'a str>,
    pub quotes: &'a [OrchPlanReplyQuote],
    pub working: bool,
    pub base_spec_snapshot: Option<&'a str>,
}


pub fn create_plan_side_chat(
    db: &Database,
    p: CreateOrchPlanSideChatParams<'_>,
) -> Result<OrchPlanSideChat, String> {
    let id = format!("{PLAN_SIDE_CHAT_ID_PREFIX}{}", Uuid::new_v4());
    let now = now_rfc3339();
    let title = cap_text(p.title, 80);
    let highlight_text = cap_text(p.highlight_text, 4_000);
    let section_heading = opt_trimmed(p.section_heading).map(|h| cap_text(&h, 160));
    let question_id = opt_trimmed(p.question_id).map(|q| cap_text(&q, 160));
    let quotes_json = serde_json::to_string(p.quotes).map_err(|e| e.to_string())?;
    let working_int = if p.working { 1i64 } else { 0i64 };
    let base_snapshot = p
        .base_spec_snapshot
        .map(|s| cap_text(s, MAX_ARTIFACT_CONTENT_CHARS));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_plan_side_chats (id, decision_id, task_id, title, highlight_text, section_heading, question_id, quotes_json, status, working, base_spec_snapshot, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9, ?10,
                     (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_plan_side_chats WHERE decision_id = ?2),
                     ?11, ?11)",
            params![
                id,
                p.decision_id,
                p.task_id,
                title,
                highlight_text,
                section_heading,
                question_id,
                quotes_json,
                working_int,
                base_snapshot,
                now
            ],
        )
        .map_err(|e| format!("insert plan side chat: {e}"))?;
        Ok(())
    })?;
    get_plan_side_chat(db, &id)?.ok_or_else(|| "Failed to load created plan side chat".to_string())
}


pub fn get_plan_side_chat(db: &Database, id: &str) -> Result<Option<OrchPlanSideChat>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {PLAN_SIDE_CHAT_COLS} FROM orch_plan_side_chats WHERE id = ?1"),
            params![id],
            row_to_plan_side_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


fn query_plan_side_chats(
    db: &Database,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<OrchPlanSideChat>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PLAN_SIDE_CHAT_COLS} FROM orch_plan_side_chats WHERE {filter} ORDER BY decision_id, position"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(args, row_to_plan_side_chat)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn list_plan_side_chats(
    db: &Database,
    decision_id: &str,
) -> Result<Vec<OrchPlanSideChat>, String> {
    query_plan_side_chats(db, "decision_id = ?1", params![decision_id])
}


pub fn list_task_plan_side_chats(
    db: &Database,
    task_id: &str,
) -> Result<Vec<OrchPlanSideChat>, String> {
    query_plan_side_chats(db, "task_id = ?1", params![task_id])
}


pub fn list_plan_side_chats_for_pending_tasks(
    db: &Database,
) -> Result<Vec<OrchPlanSideChat>, String> {
    query_plan_side_chats(
        db,
        "decision_id IN (SELECT id FROM orch_decisions WHERE status = 'pending')",
        [],
    )
}


pub fn update_plan_side_chat_model(
    db: &Database,
    id: &str,
    model_override: Option<&str>,
) -> Result<Option<OrchPlanSideChat>, String> {
    let cleaned = opt_trimmed(model_override).map(|m| cap_text(&m, 160));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats SET model_override = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, cleaned, now_rfc3339()],
        )
        .map_err(|e| format!("update plan side chat model: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_plan_side_chat(db, id)
}


pub fn save_plan_side_chat_branch(
    db: &Database,
    id: &str,
    draft_spec_markdown: Option<&str>,
    draft_questions: Option<&[OrchDecisionQuestion]>,
    edits: &[OrchPlanSideChatEdit],
    conflict_note: Option<&str>,
) -> Result<Option<OrchPlanSideChat>, String> {
    let spec_capped = draft_spec_markdown.map(|s| cap_text(s, MAX_ARTIFACT_CONTENT_CHARS));
    let draft_questions_json = draft_questions
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    let edits_json = serde_json::to_string(edits).map_err(|e| e.to_string())?;
    let conflict = opt_trimmed(conflict_note).map(|c| cap_text(&c, 1_000));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats
             SET draft_spec_markdown = ?2,
                 draft_questions_json = ?3,
                 edits_json = ?4,
                 conflict_note = ?5,
                 updated_at = ?6
             WHERE id = ?1",
            params![
                id,
                spec_capped,
                draft_questions_json,
                edits_json,
                conflict,
                now_rfc3339()
            ],
        )
        .map_err(|e| format!("save plan side chat branch: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_plan_side_chat(db, id)
}


pub fn set_plan_side_chat_status(
    db: &Database,
    id: &str,
    status: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats SET status = ?2, working = 0, updated_at = ?3 WHERE id = ?1",
            params![id, status, now_rfc3339()],
        )
        .map(|affected| affected > 0)
        .map_err(|e| format!("set plan side chat status: {e}"))
    })
}


pub fn set_plan_side_chat_working(
    db: &Database,
    id: &str,
    working: bool,
    error: Option<&str>,
) -> Result<Option<OrchPlanSideChat>, String> {
    let working_int = if working { 1i64 } else { 0i64 };
    let cleaned_error = opt_trimmed(error).map(|e| cap_text(&e, 1_000));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats SET working = ?2, error = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, working_int, cleaned_error, now_rfc3339()],
        )
        .map_err(|e| format!("set plan side chat working: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_plan_side_chat(db, id)
}

pub fn reset_interrupted_plan_side_chats(db: &Database) -> Result<usize, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats
             SET working = 0, error = 'Interrupted when Roger restarted. Try again.', updated_at = ?1
             WHERE working = 1 AND error IS NOT ?2",
            params![now_rfc3339(), HUB_UPDATE_WAIT_REASON],
        )
        .map_err(|e| format!("reset interrupted plan side chats: {e}"))
    })
}


pub fn list_held_plan_side_chats(db: &Database) -> Result<Vec<OrchPlanSideChat>, String> {
    query_plan_side_chats(
        db,
        "working = 1 AND error = ?1",
        params![HUB_UPDATE_WAIT_REASON],
    )
}


pub fn set_plan_side_chat_settled(
    db: &Database,
    id: &str,
    settled: bool,
) -> Result<Option<OrchPlanSideChat>, String> {
    let settled_int = if settled { 1i64 } else { 0i64 };
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats SET settled = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, settled_int, now_rfc3339()],
        )
        .map_err(|e| format!("set plan side chat settled: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_plan_side_chat(db, id)
}


pub fn set_plan_side_chat_applied_live(
    db: &Database,
    id: &str,
    applied_live: bool,
    base_spec_snapshot: Option<&str>,
) -> Result<Option<OrchPlanSideChat>, String> {
    let applied_int = if applied_live { 1i64 } else { 0i64 };
    let snap = base_spec_snapshot.map(|s| cap_text(s, MAX_ARTIFACT_CONTENT_CHARS));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_plan_side_chats
             SET applied_live = ?2,
                 base_spec_snapshot = COALESCE(base_spec_snapshot, ?3),
                 updated_at = ?4
             WHERE id = ?1",
            params![id, applied_int, snap, now_rfc3339()],
        )
        .map_err(|e| format!("set plan side chat applied_live: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_plan_side_chat(db, id)
}


const ARTIFACT_SIDE_CHAT_COLS: &str = "id, artifact_id, task_id, title, anchor_kind, anchor_json, status, model_override, draft_content, edits_json, conflict_note, sent_to_thread_at, resolved_at, position, created_at, updated_at";


fn row_to_artifact_side_chat(r: &Row<'_>) -> rusqlite::Result<OrchArtifactSideChat> {
    let anchor_json: Option<String> = r.get(5)?;
    let edits_json: String = r.get(9)?;
    Ok(OrchArtifactSideChat {
        id: r.get(0)?,
        artifact_id: r.get(1)?,
        task_id: r.get(2)?,
        title: r.get(3)?,
        anchor_kind: r.get(4)?,
        anchor: anchor_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        status: r.get(6)?,
        model_override: r.get(7)?,
        draft_content: r.get(8)?,
        edits: serde_json::from_str(&edits_json).unwrap_or_default(),
        conflict_note: r.get(10)?,
        sent_to_thread_at: r.get(11)?,
        resolved_at: r.get(12)?,
        position: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        messages: Vec::new(),
    })
}


pub struct CreateOrchArtifactSideChatParams<'a> {
    pub artifact_id: &'a str,
    pub task_id: &'a str,
    pub title: &'a str,
    pub anchor_kind: &'a str,
    pub anchor: Option<&'a OrchSideChatQuote>,
}


pub fn create_artifact_side_chat(
    db: &Database,
    p: CreateOrchArtifactSideChatParams<'_>,
) -> Result<OrchArtifactSideChat, String> {
    let id = format!("{ARTIFACT_SIDE_CHAT_ID_PREFIX}{}", Uuid::new_v4());
    let now = now_rfc3339();
    let title = cap_text(p.title, 80);
    let anchor_kind = match p.anchor_kind {
        "text" | "element" => p.anchor_kind,
        _ => "general",
    };
    let anchor_json = p
        .anchor
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifact_side_chats (id, artifact_id, task_id, title, anchor_kind, anchor_json, status, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open',
                     (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_artifact_side_chats WHERE artifact_id = ?2),
                     ?7, ?7)",
            params![id, p.artifact_id, p.task_id, title, anchor_kind, anchor_json, now],
        )
        .map_err(|e| format!("insert artifact side chat: {e}"))?;
        Ok(())
    })?;
    get_artifact_side_chat(db, &id)?
        .ok_or_else(|| "Failed to load created artifact side chat".to_string())
}


pub fn get_artifact_side_chat(
    db: &Database,
    id: &str,
) -> Result<Option<OrchArtifactSideChat>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!(
                "SELECT {ARTIFACT_SIDE_CHAT_COLS} FROM orch_artifact_side_chats WHERE id = ?1"
            ),
            params![id],
            row_to_artifact_side_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


fn query_artifact_side_chats(
    db: &Database,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<OrchArtifactSideChat>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ARTIFACT_SIDE_CHAT_COLS} FROM orch_artifact_side_chats WHERE {filter} ORDER BY artifact_id, position"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(args, row_to_artifact_side_chat)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn list_artifact_side_chats(
    db: &Database,
    artifact_id: &str,
) -> Result<Vec<OrchArtifactSideChat>, String> {
    query_artifact_side_chats(db, "artifact_id = ?1", params![artifact_id])
}


pub fn list_task_artifact_side_chats(
    db: &Database,
    task_id: &str,
) -> Result<Vec<OrchArtifactSideChat>, String> {
    query_artifact_side_chats(db, "task_id = ?1", params![task_id])
}


pub fn update_artifact_side_chat_model(
    db: &Database,
    id: &str,
    model_override: Option<&str>,
) -> Result<Option<OrchArtifactSideChat>, String> {
    let cleaned = opt_trimmed(model_override).map(|m| cap_text(&m, 160));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats SET model_override = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, cleaned, now_rfc3339()],
        )
        .map_err(|e| format!("update artifact side chat model: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_artifact_side_chat(db, id)
}


pub fn save_artifact_side_chat_branch(
    db: &Database,
    id: &str,
    draft_content: Option<&str>,
    edits: &[OrchArtifactSideChatEdit],
    conflict_note: Option<&str>,
) -> Result<Option<OrchArtifactSideChat>, String> {
    let content_capped = draft_content.map(|s| cap_text(s, MAX_ARTIFACT_CONTENT_CHARS));
    let edits_json = serde_json::to_string(edits).map_err(|e| e.to_string())?;
    let conflict = opt_trimmed(conflict_note).map(|c| cap_text(&c, 1_000));
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats
             SET draft_content = ?2,
                 edits_json = ?3,
                 conflict_note = ?4,
                 updated_at = ?5
             WHERE id = ?1",
            params![id, content_capped, edits_json, conflict, now_rfc3339()],
        )
        .map_err(|e| format!("save artifact side chat branch: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_artifact_side_chat(db, id)
}


pub fn set_artifact_side_chat_status(
    db: &Database,
    id: &str,
    status: &str,
) -> Result<bool, String> {
    let now = now_rfc3339();
    let resolved_at = (status == "resolved").then_some(now.clone());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats
             SET status = ?2,
                 resolved_at = CASE WHEN ?2 = 'resolved' THEN COALESCE(resolved_at, ?3) WHEN ?2 = 'open' THEN NULL ELSE resolved_at END,
                 updated_at = ?4
             WHERE id = ?1",
            params![id, status, resolved_at, now],
        )
        .map(|affected| affected > 0)
        .map_err(|e| format!("set artifact side chat status: {e}"))
    })
}

pub fn update_artifact_side_chat_anchor(
    db: &Database,
    id: &str,
    anchor: &OrchSideChatQuote,
) -> Result<Option<OrchArtifactSideChat>, String> {
    let anchor_json = serde_json::to_string(anchor).map_err(|e| e.to_string())?;
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats SET anchor_json = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, anchor_json, now_rfc3339()],
        )
        .map_err(|e| format!("update artifact side chat anchor: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_artifact_side_chat(db, id)
}


pub fn mark_artifact_side_chat_sent(
    db: &Database,
    id: &str,
) -> Result<Option<OrchArtifactSideChat>, String> {
    let now = now_rfc3339();
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats SET sent_to_thread_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )
        .map_err(|e| format!("mark artifact side chat sent: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_artifact_side_chat(db, id)
}


fn row_to_artifact_side_chat_message(
    r: &Row<'_>,
) -> rusqlite::Result<OrchArtifactSideChatMessage> {
    let attachments_json: String = r.get(4)?;
    let quotes_json: String = r.get(5)?;
    let thoughts_json: String = r.get(6)?;
    let tool_calls_json: String = r.get(7)?;
    Ok(OrchArtifactSideChatMessage {
        id: r.get(0)?,
        chat_id: r.get(1)?,
        role: r.get(2)?,
        content: r.get(3)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        quotes: serde_json::from_str(&quotes_json).unwrap_or_default(),
        thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
        tool_calls: serde_json::from_str(&tool_calls_json).unwrap_or_default(),
        thread_proposals: Vec::new(),
        created_at: r.get(8)?,
    })
}


#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub fn add_artifact_side_chat_message(
    db: &Database,
    chat_id: &str,
    role: &str,
    content: &str,
    attachments: &[Attachment],
    quotes: &[OrchSideChatQuote],
    thoughts: &[String],
    tool_calls: &[ToolCallRecord],
) -> Result<OrchArtifactSideChatMessage, String> {
    let id = format!("asmsg_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let content_capped = cap_text(content, 64_000);
    let attachments_json = serde_json::to_string(attachments).map_err(|e| e.to_string())?;
    let quotes_json = serde_json::to_string(quotes).map_err(|e| e.to_string())?;
    let thoughts_json = serde_json::to_string(thoughts).map_err(|e| e.to_string())?;
    let tool_calls_json = serde_json::to_string(tool_calls).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifact_side_chat_messages (id, chat_id, role, content, attachments_json, quotes_json, thoughts_json, tool_calls_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                chat_id,
                role,
                content_capped,
                attachments_json,
                quotes_json,
                thoughts_json,
                tool_calls_json,
                now
            ],
        )
        .map_err(|e| format!("insert artifact side chat message: {e}"))?;
        let _ = conn.execute(
            "UPDATE orch_artifact_side_chats SET updated_at = ?2 WHERE id = ?1",
            params![chat_id, now],
        );
        Ok(())
    })?;
    Ok(OrchArtifactSideChatMessage {
        id,
        chat_id: chat_id.to_string(),
        role: role.to_string(),
        content: content_capped,
        attachments: attachments.to_vec(),
        quotes: quotes.to_vec(),
        thoughts: thoughts.to_vec(),
        tool_calls: tool_calls.to_vec(),
        thread_proposals: Vec::new(),
        created_at: now,
    })
}


pub fn list_artifact_side_chat_messages(
    db: &Database,
    chat_id: &str,
) -> Result<Vec<OrchArtifactSideChatMessage>, String> {
    let mut messages = db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, attachments_json, quotes_json, thoughts_json, tool_calls_json, created_at
                 FROM orch_artifact_side_chat_messages
                 WHERE chat_id = ?1
                 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![chat_id], row_to_artifact_side_chat_message)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })?;
    if !messages.is_empty() {
        let proposals = list_thread_proposals_for_chat(db, "artifact_side", chat_id)?;
        if !proposals.is_empty() {
            let mut by_msg: std::collections::HashMap<String, Vec<_>> =
                std::collections::HashMap::new();
            for proposal in proposals {
                by_msg
                    .entry(proposal.message_id.clone())
                    .or_default()
                    .push(proposal);
            }
            for msg in &mut messages {
                if let Some(list) = by_msg.remove(&msg.id) {
                    msg.thread_proposals = list;
                }
            }
        }
    }
    Ok(messages)
}


const STANDALONE_CHAT_COLS: &str =
    "id, project_id, title, status, model_override, context_items_json, position, created_at, updated_at";


fn row_to_standalone_chat(r: &Row<'_>) -> rusqlite::Result<OrchStandaloneChat> {
    let context_items_json: String = r.get(5)?;
    Ok(OrchStandaloneChat {
        id: r.get(0)?,
        scope: "standalone".to_string(),
        task_id: None,
        decision_id: None,
        artifact_id: None,
        project_id: r.get(1)?,
        title: r.get(2)?,
        status: r.get(3)?,
        model_override: r.get(4)?,
        context_items: serde_json::from_str(&context_items_json).unwrap_or_default(),
        position: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        messages: Vec::new(),
    })
}


pub struct CreateOrchStandaloneChatParams<'a> {
    pub project_id: Option<&'a str>,
    pub title: &'a str,
    pub model_override: Option<&'a str>,
    pub context_items: &'a [AttachedContextItem],
}


pub fn create_standalone_chat(
    db: &Database,
    p: CreateOrchStandaloneChatParams<'_>,
) -> Result<OrchStandaloneChat, String> {
    let id = format!("{STANDALONE_CHAT_ID_PREFIX}{}", Uuid::new_v4());
    let now = now_rfc3339();
    let title = cap_text(p.title, 80);
    let project_id = opt_trimmed(p.project_id);
    let model_override = opt_trimmed(p.model_override).map(|m| cap_text(&m, 160));
    let context_items_json =
        serde_json::to_string(p.context_items).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_standalone_chats (id, project_id, title, status, model_override, context_items_json, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'open', ?4, ?5,
                     (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_standalone_chats),
                     ?6, ?6)",
            params![id, project_id, title, model_override, context_items_json, now],
        )
        .map_err(|e| format!("insert standalone chat: {e}"))?;
        Ok(())
    })?;
    get_standalone_chat(db, &id)?
        .ok_or_else(|| "Failed to load created standalone chat".to_string())
}


pub fn get_standalone_chat(
    db: &Database,
    id: &str,
) -> Result<Option<OrchStandaloneChat>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {STANDALONE_CHAT_COLS} FROM orch_standalone_chats WHERE id = ?1"),
            params![id],
            row_to_standalone_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


pub fn list_standalone_chats(db: &Database) -> Result<Vec<OrchStandaloneChat>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {STANDALONE_CHAT_COLS} FROM orch_standalone_chats WHERE status != 'discarded' ORDER BY position ASC, created_at ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_standalone_chat)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


pub fn update_standalone_chat(
    db: &Database,
    id: &str,
    title: Option<&str>,
    project_id: Option<Option<&str>>,
    model_override: Option<Option<&str>>,
) -> Result<Option<OrchStandaloneChat>, String> {
    let Some(existing) = get_standalone_chat(db, id)? else {
        return Ok(None);
    };
    let next_title = match title {
        Some(t) => {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                existing.title
            } else {
                cap_text(trimmed, 80)
            }
        }
        None => existing.title,
    };
    let next_project_id = match project_id {
        Some(p) => opt_trimmed(p),
        None => existing.project_id,
    };
    let next_model_override = match model_override {
        Some(m) => opt_trimmed(m).map(|v| cap_text(&v, 160)),
        None => existing.model_override,
    };
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_standalone_chats
             SET title = ?2, project_id = ?3, model_override = ?4, updated_at = ?5
             WHERE id = ?1",
            params![id, next_title, next_project_id, next_model_override, now_rfc3339()],
        )
        .map_err(|e| format!("update standalone chat: {e}"))
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_standalone_chat(db, id)
}


pub fn set_standalone_chat_status(
    db: &Database,
    id: &str,
    status: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_standalone_chats SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status, now_rfc3339()],
        )
        .map(|affected| affected > 0)
        .map_err(|e| format!("set standalone chat status: {e}"))
    })
}


fn row_to_standalone_chat_message(r: &Row<'_>) -> rusqlite::Result<OrchStandaloneChatMessage> {
    let attachments_json: String = r.get(4)?;
    let thoughts_json: String = r.get(5)?;
    let tool_calls_json: String = r.get(6)?;
    let artifact_ids_json: String = r.get(7)?;
    Ok(OrchStandaloneChatMessage {
        id: r.get(0)?,
        chat_id: r.get(1)?,
        role: r.get(2)?,
        content: r.get(3)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
        tool_calls: serde_json::from_str(&tool_calls_json).unwrap_or_default(),
        artifact_ids: serde_json::from_str(&artifact_ids_json).unwrap_or_default(),
        thread_proposals: Vec::new(),
        created_at: r.get(8)?,
    })
}


#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub fn add_standalone_chat_message(
    db: &Database,
    chat_id: &str,
    role: &str,
    content: &str,
    attachments: &[Attachment],
    thoughts: &[String],
    tool_calls: &[ToolCallRecord],
    artifact_ids: &[String],
) -> Result<OrchStandaloneChatMessage, String> {
    let id = format!("smsg_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let content_capped = cap_text(content, 64_000);
    let attachments_json = serde_json::to_string(attachments).map_err(|e| e.to_string())?;
    let thoughts_json = serde_json::to_string(thoughts).map_err(|e| e.to_string())?;
    let tool_calls_json = serde_json::to_string(tool_calls).map_err(|e| e.to_string())?;
    let artifact_ids_json = serde_json::to_string(artifact_ids).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_standalone_chat_messages (id, chat_id, role, content, attachments_json, thoughts_json, tool_calls_json, artifact_ids_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                chat_id,
                role,
                content_capped,
                attachments_json,
                thoughts_json,
                tool_calls_json,
                artifact_ids_json,
                now
            ],
        )
        .map_err(|e| format!("insert standalone chat message: {e}"))?;
        let _ = conn.execute(
            "UPDATE orch_standalone_chats SET updated_at = ?2 WHERE id = ?1",
            params![chat_id, now],
        );
        Ok(())
    })?;
    Ok(OrchStandaloneChatMessage {
        id,
        chat_id: chat_id.to_string(),
        role: role.to_string(),
        content: content_capped,
        attachments: attachments.to_vec(),
        thoughts: thoughts.to_vec(),
        tool_calls: tool_calls.to_vec(),
        artifact_ids: artifact_ids.to_vec(),
        thread_proposals: Vec::new(),
        created_at: now,
    })
}


pub fn list_standalone_chat_messages(
    db: &Database,
    chat_id: &str,
) -> Result<Vec<OrchStandaloneChatMessage>, String> {
    let mut messages = db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, attachments_json, thoughts_json, tool_calls_json, artifact_ids_json, created_at
                 FROM orch_standalone_chat_messages
                 WHERE chat_id = ?1
                 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![chat_id], row_to_standalone_chat_message)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })?;
    if !messages.is_empty() {
        let proposals = list_thread_proposals_for_chat(db, "standalone", chat_id)?;
        if !proposals.is_empty() {
            let mut by_msg: std::collections::HashMap<String, Vec<_>> =
                std::collections::HashMap::new();
            for proposal in proposals {
                by_msg
                    .entry(proposal.message_id.clone())
                    .or_default()
                    .push(proposal);
            }
            for msg in &mut messages {
                if let Some(list) = by_msg.remove(&msg.id) {
                    msg.thread_proposals = list;
                }
            }
        }
    }
    Ok(messages)
}

