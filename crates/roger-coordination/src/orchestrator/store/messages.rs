use super::now_rfc3339;
use super::super::types::{OrchQueuedMessage, OrchTaskMessage};
use crate::db::Database;
use crate::models::{Attachment, ToolCallRecord};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize};
use uuid::Uuid;

/// why: tool payloads can run to megabytes of base64 screenshots; deserializing into this never builds them.
#[derive(Deserialize)]
struct ToolCallHeader {
    id: String,
    title: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    status: String,
}


impl From<ToolCallHeader> for ToolCallRecord {
    fn from(header: ToolCallHeader) -> Self {
        Self {
            id: header.id,
            title: header.title,
            kind: header.kind,
            status: header.status,
            input: None,
            output: None,
            diff: None,
        }
    }
}


fn row_to_message<C>(r: &Row<'_>) -> rusqlite::Result<OrchTaskMessage>
where
    C: DeserializeOwned + Into<ToolCallRecord>,
{
    let attachments_json: String = r.get(4)?;
    let thoughts_json: String = r.get(5)?;
    let tool_calls_json: String = r.get(6)?;
    Ok(OrchTaskMessage {
        id: r.get(0)?,
        task_id: r.get(1)?,
        role: r.get(2)?,
        content: r.get(3)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
        tool_calls: serde_json::from_str::<Vec<C>>(&tool_calls_json)
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect(),
        created_at: r.get(7)?,
    })
}


pub fn add_task_message(
    db: &Database,
    task_id: &str,
    role: &str,
    content: &str,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
) -> Result<OrchTaskMessage, String> {
    add_task_message_with_attachments(
        db,
        task_id,
        role,
        content,
        Vec::new(),
        thoughts,
        tool_calls,
    )
}


pub fn add_task_message_with_attachments(
    db: &Database,
    task_id: &str,
    role: &str,
    content: &str,
    attachments: Vec<Attachment>,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
) -> Result<OrchTaskMessage, String> {
    let message = new_message(task_id, role, content, attachments, thoughts, tool_calls)?;
    db.with_conn(|conn| insert_message(conn, &message))?;
    Ok(message)
}

/// why: one transaction, so a result sent again always finds the reply it has to replace.
pub fn add_remote_reply(
    db: &Database,
    task_id: &str,
    run_id: &str,
    content: &str,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
) -> Result<OrchTaskMessage, String> {
    let message = new_message(task_id, "assistant", content, Vec::new(), thoughts, tool_calls)?;
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        insert_message(&tx, &message)?;
        tx.execute(
            "UPDATE orch_remote_runs
             SET partial_message_ids_json = json_insert(partial_message_ids_json, '$[#]', ?3)
             WHERE task_id = ?1 AND run_id = ?2",
            params![task_id, run_id, message.id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    })?;
    Ok(message)
}

fn new_message(
    task_id: &str,
    role: &str,
    content: &str,
    attachments: Vec<Attachment>,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
) -> Result<OrchTaskMessage, String> {
    let role = match role {
        "user" | "assistant" => role.to_string(),
        other => return Err(format!("Invalid task message role '{other}'")),
    };
    Ok(OrchTaskMessage {
        id: format!("omsg_{}", Uuid::new_v4()),
        task_id: task_id.to_string(),
        role,
        content: content.to_string(),
        attachments,
        thoughts,
        tool_calls,
        created_at: now_rfc3339(),
    })
}

fn insert_message(conn: &Connection, message: &OrchTaskMessage) -> Result<(), String> {
    let attachments_json = serde_json::to_string(&message.attachments).map_err(|e| e.to_string())?;
    let thoughts_json = serde_json::to_string(&message.thoughts).map_err(|e| e.to_string())?;
    let tool_calls_json = serde_json::to_string(&message.tool_calls).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO orch_task_messages (id, task_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            message.id,
            message.task_id,
            message.role,
            message.content,
            attachments_json,
            thoughts_json,
            tool_calls_json,
            message.created_at
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}


pub fn delete_task_message(db: &Database, id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute("DELETE FROM orch_task_messages WHERE id = ?1", params![id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}


pub fn list_task_messages(db: &Database, task_id: &str) -> Result<Vec<OrchTaskMessage>, String> {
    query_task_messages::<ToolCallRecord>(db, task_id)
}


pub fn list_task_messages_without_tool_payloads(
    db: &Database,
    task_id: &str,
) -> Result<Vec<OrchTaskMessage>, String> {
    query_task_messages::<ToolCallHeader>(db, task_id)
}


fn query_task_messages<C>(db: &Database, task_id: &str) -> Result<Vec<OrchTaskMessage>, String>
where
    C: DeserializeOwned + Into<ToolCallRecord>,
{
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, task_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at
                 FROM orch_task_messages
                 WHERE task_id = ?1
                 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![task_id], row_to_message::<C>)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}


fn row_to_queued_message(r: &Row<'_>) -> rusqlite::Result<OrchQueuedMessage> {
    let attachments_json: String = r.get(3)?;
    Ok(OrchQueuedMessage {
        id: r.get(0)?,
        task_id: r.get(1)?,
        content: r.get(2)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}


pub fn enqueue_task_message(
    db: &Database,
    task_id: &str,
    content: &str,
    attachments: &[Attachment],
) -> Result<OrchQueuedMessage, String> {
    let id = format!("oqm_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let attachments_json = serde_json::to_string(attachments).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_queued_messages (id, task_id, content, attachments_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![id, task_id, content, attachments_json, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    Ok(OrchQueuedMessage {
        id,
        task_id: task_id.to_string(),
        content: content.to_string(),
        attachments: attachments.to_vec(),
        created_at: now.clone(),
        updated_at: now,
    })
}


pub fn list_queued_messages(db: &Database, task_id: &str) -> Result<Vec<OrchQueuedMessage>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, task_id, content, attachments_json, created_at, updated_at
                 FROM orch_queued_messages
                 WHERE task_id = ?1
                 ORDER BY created_at, rowid",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![task_id], row_to_queued_message)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}


pub fn get_queued_message(
    db: &Database,
    task_id: &str,
    message_id: &str,
) -> Result<Option<OrchQueuedMessage>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT id, task_id, content, attachments_json, created_at, updated_at
             FROM orch_queued_messages
             WHERE task_id = ?1 AND id = ?2",
            params![task_id, message_id],
            row_to_queued_message,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}


pub fn update_queued_message(
    db: &Database,
    task_id: &str,
    message_id: &str,
    content: &str,
    attachments: Option<&[Attachment]>,
) -> Result<Option<OrchQueuedMessage>, String> {
    let now = now_rfc3339();
    let attachments_json = attachments
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    let affected = db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_queued_messages SET content = ?1, attachments_json = COALESCE(?2, attachments_json), updated_at = ?3 WHERE task_id = ?4 AND id = ?5",
            params![content, attachments_json, now, task_id, message_id],
        )
        .map_err(|e| e.to_string())
    })?;
    if affected == 0 {
        return Ok(None);
    }
    get_queued_message(db, task_id, message_id)
}


pub fn delete_queued_message(
    db: &Database,
    task_id: &str,
    message_id: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute(
                "DELETE FROM orch_queued_messages WHERE task_id = ?1 AND id = ?2",
                params![task_id, message_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })
}


pub fn delete_queued_messages_by_ids(
    db: &Database,
    task_id: &str,
    ids: &[String],
) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    db.with_conn(|conn| {
        for id in ids {
            conn.execute(
                "DELETE FROM orch_queued_messages WHERE task_id = ?1 AND id = ?2",
                params![task_id, id],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}


pub fn restore_queued_messages(
    db: &Database,
    messages: &[OrchQueuedMessage],
) -> Result<(), String> {
    if messages.is_empty() {
        return Ok(());
    }
    db.with_conn(|conn| {
        for m in messages {
            let attachments_json =
                serde_json::to_string(&m.attachments).map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT OR IGNORE INTO orch_queued_messages (id, task_id, content, attachments_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![m.id, m.task_id, m.content, attachments_json, m.created_at, m.updated_at],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}


pub fn clear_queued_messages(db: &Database, task_id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM orch_queued_messages WHERE task_id = ?1",
            params![task_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

