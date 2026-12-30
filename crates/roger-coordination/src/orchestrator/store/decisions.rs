use super::{
    list_thread_proposals_for_chat, now_rfc3339, opt_trimmed, MAX_SUMMARY_CHARS, MAX_TITLE_CHARS,
    PLAN_REPLY_ID_PREFIX, PLAN_SIDE_CHAT_ID_PREFIX,
};
use super::super::types::{
    cap_text, normalize_decision_kind, OrchDecision, OrchDecisionChatMessage, OrchDecisionOption,
    OrchDecisionQuestion,
};
use crate::db::Database;
use crate::models::{Attachment, ToolCallRecord};
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

const MAX_QUESTION_CHARS: usize = 4_000;


const MAX_ANSWER_CHARS: usize = 8_000;


const DECISION_COLS: &str = "id, task_id, kind, title, question, summary, options_json, questions_json, status, answer, created_at, resolved_at, outcome";


#[derive(Debug, Clone, Default)]
pub struct CreateOrchDecisionParams {
    pub task_id: String,
    pub kind: Option<String>,
    pub title: String,
    pub question: String,
    pub summary: String,
    pub options: Vec<OrchDecisionOption>,
    pub questions: Vec<OrchDecisionQuestion>,
}


fn row_to_decision(r: &Row<'_>) -> rusqlite::Result<OrchDecision> {
    let kind_raw: String = r.get(2)?;
    let kind = normalize_decision_kind(Some(&kind_raw)).unwrap_or_else(|_| "decision".to_string());
    let options_json: String = r.get(6)?;
    let questions_json: String = r.get(7)?;
    Ok(OrchDecision {
        id: r.get(0)?,
        task_id: r.get(1)?,
        kind,
        title: r.get(3)?,
        question: r.get(4)?,
        summary: r.get(5)?,
        options: serde_json::from_str(&options_json).unwrap_or_default(),
        questions: serde_json::from_str(&questions_json).unwrap_or_default(),
        status: r.get(8)?,
        answer: r.get(9)?,
        created_at: r.get(10)?,
        resolved_at: r.get(11)?,
        outcome: r.get(12)?,
    })
}


fn sanitize_decision_options(raw: Vec<OrchDecisionOption>) -> Vec<OrchDecisionOption> {
    raw.into_iter()
        .filter_map(|opt| {
            let label = cap_text(&opt.label, 200);
            if label.is_empty() {
                return None;
            }
            let id = {
                let raw = opt.id.trim();
                if raw.is_empty() {
                    format!("opt_{}", Uuid::new_v4().simple())
                } else {
                    raw.to_string()
                }
            };
            Some(OrchDecisionOption {
                id,
                label,
                description: opt_trimmed(opt.description.as_deref()),
                recommended: opt.recommended,
                terminal_command: opt_trimmed(opt.terminal_command.as_deref())
                    .map(|c| cap_text(&c, 200)),
                routing: opt.routing,
            })
        })
        .collect()
}


fn sanitize_decision_questions(raw: Vec<OrchDecisionQuestion>) -> Vec<OrchDecisionQuestion> {
    raw.into_iter()
        .filter_map(|q| {
            let prompt = cap_text(&q.prompt, MAX_QUESTION_CHARS);
            if prompt.is_empty() {
                return None;
            }
            let id = {
                let raw = q.id.trim();
                if raw.is_empty() {
                    format!("q_{}", Uuid::new_v4().simple())
                } else {
                    raw.to_string()
                }
            };
            Some(OrchDecisionQuestion {
                id,
                prompt,
                section_heading: opt_trimmed(q.section_heading.as_deref())
                    .map(|h| cap_text(&h, 160)),
                options: sanitize_decision_options(q.options),
                allow_custom: q.allow_custom,
            })
        })
        .collect()
}


pub fn create_decision(db: &Database, p: CreateOrchDecisionParams) -> Result<OrchDecision, String> {
    let kind = normalize_decision_kind(p.kind.as_deref())?;
    let mut question = cap_text(&p.question, MAX_QUESTION_CHARS);
    if question.is_empty() {
        if kind == "plan" {
            question = "Review the plan and settle open decisions before building.".to_string();
        } else {
            return Err("Decision question cannot be empty".to_string());
        }
    }
    let title = {
        let t = cap_text(&p.title, MAX_TITLE_CHARS);
        if t.is_empty() {
            cap_text(&question, MAX_TITLE_CHARS)
        } else {
            t
        }
    };
    let summary = cap_text(&p.summary, MAX_SUMMARY_CHARS);
    let options = sanitize_decision_options(p.options);
    let questions = sanitize_decision_questions(p.questions);
    let options_json = serde_json::to_string(&options).map_err(|e| e.to_string())?;
    let questions_json = serde_json::to_string(&questions).map_err(|e| e.to_string())?;
    let id = format!("odec_{}", Uuid::new_v4());
    let now = now_rfc3339();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_decisions (id, task_id, kind, title, question, summary, options_json, questions_json, status, answer, created_at, resolved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', NULL, ?9, NULL)",
            params![
                id,
                p.task_id,
                kind,
                title,
                question,
                summary,
                options_json,
                questions_json,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    Ok(OrchDecision {
        id,
        task_id: p.task_id,
        kind,
        title,
        question,
        summary,
        options,
        questions,
        status: "pending".to_string(),
        answer: None,
        outcome: None,
        created_at: now,
        resolved_at: None,
    })
}


pub fn get_decision(db: &Database, id: &str) -> Result<Option<OrchDecision>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {DECISION_COLS} FROM orch_decisions WHERE id = ?1"),
            params![id],
            row_to_decision,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


pub fn list_decisions(db: &Database, task_id: Option<&str>) -> Result<Vec<OrchDecision>, String> {
    db.with_conn(|conn| {
        let mut stmt = if task_id.is_some() {
            conn.prepare(&format!(
                "SELECT {DECISION_COLS} FROM orch_decisions WHERE task_id = ?1 ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        } else {
            conn.prepare(&format!(
                "SELECT {DECISION_COLS} FROM orch_decisions ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        };
        let rows = if let Some(tid) = task_id {
            stmt.query_map(params![tid], row_to_decision)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            stmt.query_map([], row_to_decision)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        Ok(rows)
    })
}


pub fn pending_results(db: &Database, task_id: &str) -> Result<Option<OrchDecision>, String> {
    Ok(list_decisions(db, Some(task_id))?
        .into_iter()
        .find(|d| d.kind == "results" && d.status == "pending"))
}


/// why: Replaces what a pending card says, keeping its id so replies and notes stay attached.
pub fn revise_decision(
    db: &Database,
    id: &str,
    summary: &str,
    options: Vec<OrchDecisionOption>,
) -> Result<Option<OrchDecision>, String> {
    let options_json =
        serde_json::to_string(&sanitize_decision_options(options)).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET summary = ?2, options_json = ?3 WHERE id = ?1 AND status = 'pending'",
            params![id, cap_text(summary, MAX_SUMMARY_CHARS), options_json],
        )
        .map_err(|e| e.to_string())
    })?;
    get_decision(db, id)
}


pub fn update_decision_questions(
    db: &Database,
    id: &str,
    questions: Vec<OrchDecisionQuestion>,
) -> Result<Option<OrchDecision>, String> {
    let sanitized = sanitize_decision_questions(questions);
    let questions_json = serde_json::to_string(&sanitized).map_err(|e| e.to_string())?;
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET questions_json = ?2 WHERE id = ?1 AND status = 'pending'",
            params![id, questions_json],
        )
        .map_err(|e| e.to_string())
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_decision(db, id)
}


pub fn count_pending_decisions_for_task(db: &Database, task_id: &str) -> Result<i64, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT COUNT(*) FROM orch_decisions WHERE task_id = ?1 AND status = 'pending'",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    })
}


pub fn resolve_decision(
    db: &Database,
    id: &str,
    status: &str,
    answer: Option<&str>,
) -> Result<Option<OrchDecision>, String> {
    let now = now_rfc3339();
    let answer_val = answer
        .map(|a| cap_text(a, MAX_ANSWER_CHARS))
        .filter(|s| !s.is_empty());
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET status = ?1, answer = ?2, resolved_at = ?3 WHERE id = ?4",
            params![status, answer_val, now, id],
        )
        .map_err(|e| e.to_string())
    })?;
    if updated == 0 {
        return Ok(None);
    }
    get_decision(db, id)
}


pub fn set_decision_outcome(db: &Database, id: &str, outcome: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET outcome = ?1 WHERE id = ?2",
            params![outcome, id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}


pub fn set_decision_metadata(
    db: &Database,
    decision_id: &str,
    metadata_json: Option<&str>,
) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET metadata_json = ?1 WHERE id = ?2",
            params![metadata_json, decision_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}


pub fn get_decision_metadata(
    db: &Database,
    decision_id: &str,
) -> Result<Option<String>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT metadata_json FROM orch_decisions WHERE id = ?1",
            params![decision_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(|opt| opt.flatten())
        .map_err(|e| e.to_string())
    })
}


pub fn reopen_decision(db: &Database, id: &str) -> Result<Option<OrchDecision>, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_decisions SET status = 'pending', answer = NULL, outcome = NULL, resolved_at = NULL WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())
    })?;
    get_decision(db, id)
}


pub fn normalize_decision_chat_question_id(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string()
}


fn row_to_decision_chat_message(r: &Row<'_>) -> rusqlite::Result<OrchDecisionChatMessage> {
    let attachments_json: String = r.get(5)?;
    let thoughts_json: String = r.get(6)?;
    let tool_calls_json: String = r.get(7)?;
    Ok(OrchDecisionChatMessage {
        id: r.get(0)?,
        decision_id: r.get(1)?,
        question_id: r.get(2)?,
        role: r.get(3)?,
        content: r.get(4)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
        tool_calls: serde_json::from_str(&tool_calls_json).unwrap_or_default(),
        thread_proposals: Vec::new(),
        created_at: r.get(8)?,
    })
}


#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub fn add_decision_chat_message(
    db: &Database,
    decision_id: &str,
    question_id: &str,
    role: &str,
    content: &str,
    attachments: Vec<Attachment>,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
) -> Result<OrchDecisionChatMessage, String> {
    let role = match role {
        "user" | "assistant" => role.to_string(),
        other => return Err(format!("Invalid decision chat message role '{other}'")),
    };
    let qid = normalize_decision_chat_question_id(Some(question_id));
    let id = format!("odmsg_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let attachments_json = serde_json::to_string(&attachments).map_err(|e| e.to_string())?;
    let thoughts_json = serde_json::to_string(&thoughts).map_err(|e| e.to_string())?;
    let tool_calls_json = serde_json::to_string(&tool_calls).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_decision_chat_messages (id, decision_id, question_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                decision_id,
                qid,
                role,
                content,
                attachments_json,
                thoughts_json,
                tool_calls_json,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    Ok(OrchDecisionChatMessage {
        id,
        decision_id: decision_id.to_string(),
        question_id: qid,
        role,
        content: content.to_string(),
        attachments,
        thoughts,
        tool_calls,
        thread_proposals: Vec::new(),
        created_at: now,
    })
}


pub fn list_decision_chat_messages(
    db: &Database,
    decision_id: &str,
    question_id: Option<&str>,
) -> Result<Vec<OrchDecisionChatMessage>, String> {
    let mut messages = db.with_conn(|conn| {
        if let Some(raw_qid) = question_id {
            let qid = normalize_decision_chat_question_id(Some(raw_qid));
            let mut stmt = conn
                .prepare(
                    "SELECT id, decision_id, question_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at
                     FROM orch_decision_chat_messages
                     WHERE decision_id = ?1 AND question_id = ?2
                     ORDER BY created_at ASC, rowid ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![decision_id, qid], row_to_decision_chat_message)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string());
            rows
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT id, decision_id, question_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at
                     FROM orch_decision_chat_messages
                     WHERE decision_id = ?1 AND substr(question_id, 1, length(?2)) != ?2
                     ORDER BY created_at ASC, rowid ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(
                    params![decision_id, PLAN_REPLY_ID_PREFIX],
                    row_to_decision_chat_message,
                )
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string());
            rows
        }
    })?;
    if !messages.is_empty() {
        let normalized_qid = question_id.map(|raw| normalize_decision_chat_question_id(Some(raw)));
        let proposals = match normalized_qid.as_deref() {
            Some(qid) if qid.starts_with(PLAN_SIDE_CHAT_ID_PREFIX) => {
                list_thread_proposals_for_chat(db, "plan_side", qid)?
            }
            _ => list_thread_proposals_for_chat(db, "decision", decision_id)?,
        };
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


pub fn clear_decision_chat_messages(
    db: &Database,
    decision_id: &str,
    question_id: Option<&str>,
) -> Result<usize, String> {
    db.with_conn(|conn| {
        let affected = if let Some(raw_qid) = question_id {
            let qid = normalize_decision_chat_question_id(Some(raw_qid));
            conn.execute(
                "DELETE FROM orch_decision_chat_messages WHERE decision_id = ?1 AND question_id = ?2",
                params![decision_id, qid],
            )
            .map_err(|e| e.to_string())?
        } else {
            conn.execute(
                "DELETE FROM orch_decision_chat_messages
                 WHERE decision_id = ?1 AND substr(question_id, 1, length(?2)) != ?2",
                params![decision_id, PLAN_REPLY_ID_PREFIX],
            )
            .map_err(|e| e.to_string())?
        };
        Ok(affected)
    })
}


pub fn list_decision_chat_scope_keys(
    db: &Database,
    decision_id: &str,
) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT question_id FROM orch_decision_chat_messages WHERE decision_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![decision_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}

