use super::Database;
use roger_backend_models::models::{
    AttachedContextItem, Attachment, Chat, ChatMessage, ContextWindowUsage, PlanEntry,
    ToolCallRecord, UpdateChatReq,
};
use roger_backend_models::models::CreateChatReq;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS chats (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            title_locked INTEGER NOT NULL DEFAULT 0,
            topic_divergence_json TEXT,
            dismissed_divergence_message_id TEXT,
            model TEXT NOT NULL DEFAULT 'sonnet-high',
            agent_id TEXT NOT NULL DEFAULT 'claude',
            project_id TEXT,
            branch TEXT,
            worktree_path TEXT,
            handoff_from_chat_id TEXT,
            parent_chat_id TEXT,
            quoted_text TEXT,
            pinned INTEGER NOT NULL DEFAULT 0,
            archived INTEGER NOT NULL DEFAULT 0,
            is_orchestrator INTEGER NOT NULL DEFAULT 0,
            context_usage_json TEXT,
            created_by TEXT,
            inbox_state TEXT,
            inbox_badge TEXT,
            inbox_summary TEXT,
            inbox_draft_prompt TEXT,
            inbox_context_json TEXT,
            last_message_preview TEXT NOT NULL DEFAULT '',
            last_message_at TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS chat_messages (
            id TEXT PRIMARY KEY,
            chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            model TEXT,
            attachments_json TEXT NOT NULL DEFAULT '[]',
            thoughts_json TEXT NOT NULL DEFAULT '[]',
            tool_calls_json TEXT NOT NULL DEFAULT '[]',
            plan_json TEXT NOT NULL DEFAULT '[]',
            context_items_json TEXT NOT NULL DEFAULT '[]',
            hidden INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_chat_messages_chat_created
            ON chat_messages(chat_id, created_at);
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

pub(super) fn ensure_columns(conn: &Connection) -> Result<(), String> {
    Database::ensure_columns(
        conn,
        "chats",
        &[
            ("title_locked", "INTEGER NOT NULL DEFAULT 0"),
            ("agent_id", "TEXT NOT NULL DEFAULT 'claude'"),
            ("branch", "TEXT"),
            ("worktree_path", "TEXT"),
            ("handoff_from_chat_id", "TEXT"),
            ("parent_chat_id", "TEXT"),
            ("quoted_text", "TEXT"),
            ("archived", "INTEGER NOT NULL DEFAULT 0"),
            ("is_orchestrator", "INTEGER NOT NULL DEFAULT 0"),
            ("context_usage_json", "TEXT"),
            ("created_by", "TEXT"),
        ],
    )?;
    Database::ensure_columns(
        conn,
        "chat_messages",
        &[
            ("thoughts_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("tool_calls_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("plan_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("context_items_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("hidden", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )
}

fn preview_from_content(content: &str, attachments: &[Attachment]) -> String {
    let trimmed: String = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = if !trimmed.is_empty() {
        trimmed
    } else if !attachments.is_empty() {
        let names: Vec<&str> = attachments.iter().map(|a| a.original_name.as_str()).collect();
        format!("[Attached: {}]", names.join(", "))
    } else {
        String::new()
    };
    let chars: Vec<char> = base.chars().collect();
    if chars.len() <= 120 {
        base
    } else {
        let mut s: String = chars[..119].iter().collect();
        s.push('…');
        s
    }
}

impl Database {
    const CHAT_SELECT_COLS: &'static str = "id, title, model, agent_id, project_id, branch, worktree_path, archived, is_orchestrator, context_usage_json, last_message_preview, last_message_at, created_at, updated_at";

    fn row_to_chat(r: &rusqlite::Row<'_>) -> rusqlite::Result<Chat> {
        let usage_json: Option<String> = r.get(9)?;
        let context_usage = usage_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<ContextWindowUsage>(s).ok());
        Ok(Chat {
            id: r.get(0)?,
            title: r.get(1)?,
            model: r.get(2)?,
            agent_id: r.get::<_, String>(3).unwrap_or_else(|_| "agy".to_string()),
            project_id: r.get(4)?,
            branch: r.get(5)?,
            worktree_path: r.get(6)?,
            archived: r.get::<_, i64>(7).unwrap_or(0) != 0,
            is_orchestrator: r.get::<_, i64>(8).unwrap_or(0) != 0,
            context_usage,
            last_message_preview: r.get(10)?,
            last_message_at: r.get(11)?,
            created_at: r.get(12)?,
            updated_at: r.get(13)?,
        })
    }

    pub fn get_active_orchestrator_chat(&self) -> Result<Option<Chat>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM chats WHERE is_orchestrator = 1 AND archived = 0 ORDER BY updated_at DESC, created_at DESC LIMIT 1",
                Self::CHAT_SELECT_COLS
            ),
            [],
            Self::row_to_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_orchestrator_chat(&self, agent_id: &str, model: &str) -> Result<Chat, String> {
        let now = Utc::now().to_rfc3339();
        let id = format!("chat-{}", Uuid::new_v4());
        let agent_id = {
            let trimmed = agent_id.trim();
            if trimmed.is_empty() {
                "claude".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let model = {
            let trimmed = model.trim();
            if trimmed.is_empty() {
                "sonnet-low".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO chats (id, title, title_locked, model, agent_id, pinned, archived, is_orchestrator, last_message_preview, last_message_at, created_at, updated_at)
             VALUES (?1, 'Orchestrator', 1, ?2, ?3, 0, 0, 1, '', '', ?4, ?4)",
            params![id, model, agent_id, now],
        )
        .map_err(|e| e.to_string())?;

        Ok(Chat {
            id,
            title: "Orchestrator".to_string(),
            model,
            agent_id,
            project_id: None,
            branch: None,
            worktree_path: None,
            archived: false,
            is_orchestrator: true,
            context_usage: None,
            last_message_preview: String::new(),
            last_message_at: String::new(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_chat(&self, id: &str) -> Result<Option<Chat>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!("SELECT {} FROM chats WHERE id = ?1", Self::CHAT_SELECT_COLS),
            params![id],
            Self::row_to_chat,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_chat(&self, req: CreateChatReq) -> Result<Chat, String> {
        let now = Utc::now().to_rfc3339();
        let chat = Chat {
            id: format!("chat-{}", Uuid::new_v4()),
            title: req.title.unwrap_or_else(|| "New Chat".to_string()),
            model: req.model.unwrap_or_else(|| "sonnet-high".to_string()),
            agent_id: req.agent_id.unwrap_or_else(|| "claude".to_string()),
            project_id: req.project_id,
            branch: req.branch,
            worktree_path: req.worktree_path,
            archived: false,
            is_orchestrator: false,
            context_usage: None,
            last_message_preview: String::new(),
            last_message_at: String::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO chats (id, title, model, agent_id, project_id, branch, worktree_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                chat.id,
                chat.title,
                chat.model,
                chat.agent_id,
                chat.project_id,
                chat.branch,
                chat.worktree_path,
                chat.created_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(chat)
    }

    pub fn update_chat(&self, id: &str, req: UpdateChatReq) -> Result<Option<Chat>, String> {
        let Some(mut chat) = self.get_chat(id)? else {
            return Ok(None);
        };
        let given = |value: Option<String>| {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(title) = given(req.title) {
            chat.title = title;
        }
        if let Some(model) = given(req.model) {
            chat.model = model;
        }
        if let Some(agent_id) = given(req.agent_id) {
            chat.agent_id = agent_id;
        }
        if let Some(archived) = req.archived {
            chat.archived = archived;
        }
        chat.updated_at = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET title = ?1, model = ?2, agent_id = ?3, archived = ?4, updated_at = ?5 WHERE id = ?6",
            params![
                chat.title,
                chat.model,
                chat.agent_id,
                chat.archived as i64,
                chat.updated_at,
                chat.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(chat))
    }

    pub fn touch_chat_preview(
        &self,
        chat_id: &str,
        content: &str,
        attachments: &[Attachment],
    ) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        let preview = preview_from_content(content, attachments);
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET last_message_preview = ?1, last_message_at = ?2, updated_at = ?2 WHERE id = ?3",
            params![preview, now, chat_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_chat_context_usage(
        &self,
        chat_id: &str,
        usage: Option<&ContextWindowUsage>,
    ) -> Result<(), String> {
        let usage_json = match usage {
            Some(u) => Some(serde_json::to_string(u).map_err(|e| e.to_string())?),
            None => None,
        };
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET context_usage_json = ?1 WHERE id = ?2",
            params![usage_json, chat_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_messages(&self, chat_id: &str) -> Result<Vec<ChatMessage>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, model, attachments_json, thoughts_json, tool_calls_json, plan_json, context_items_json, created_at, hidden
                 FROM chat_messages
                 WHERE chat_id = ?1
                 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![chat_id], |r| {
                let att_json: String = r.get(5)?;
                let thoughts_json: String = r.get(6)?;
                let tools_json: String = r.get(7)?;
                let plan_json: String = r.get(8)?;
                let ctx_json: String = r.get(9)?;
                Ok(ChatMessage {
                    id: r.get(0)?,
                    chat_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    model: r.get(4)?,
                    attachments: serde_json::from_str(&att_json).unwrap_or_default(),
                    thoughts: serde_json::from_str(&thoughts_json).unwrap_or_default(),
                    tool_calls: serde_json::from_str(&tools_json).unwrap_or_default(),
                    plan: serde_json::from_str(&plan_json).unwrap_or_default(),
                    context_items: serde_json::from_str(&ctx_json).unwrap_or_default(),
                    hidden: r.get::<_, i64>(11).unwrap_or(0) != 0,
                    created_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn create_message(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
    ) -> Result<ChatMessage, String> {
        self.create_message_full(
            chat_id,
            role,
            content,
            model,
            attachments,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub fn create_message_full(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
        thoughts: Vec<String>,
        tool_calls: Vec<ToolCallRecord>,
        plan: Vec<PlanEntry>,
        context_items: Vec<AttachedContextItem>,
    ) -> Result<ChatMessage, String> {
        self.create_message_full_hidden(
            chat_id,
            role,
            content,
            model,
            attachments,
            thoughts,
            tool_calls,
            plan,
            context_items,
            false,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub fn create_message_full_hidden(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        attachments: Vec<Attachment>,
        thoughts: Vec<String>,
        tool_calls: Vec<ToolCallRecord>,
        plan: Vec<PlanEntry>,
        context_items: Vec<AttachedContextItem>,
        hidden: bool,
    ) -> Result<ChatMessage, String> {
        let id = format!("msg-{}", Uuid::new_v4());
        let now = Utc::now().to_rfc3339();
        let att_json = serde_json::to_string(&attachments).map_err(|e| e.to_string())?;
        let thoughts_json = serde_json::to_string(&thoughts).map_err(|e| e.to_string())?;
        let tools_json = serde_json::to_string(&tool_calls).map_err(|e| e.to_string())?;
        let plan_json = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
        let ctx_json = serde_json::to_string(&context_items).map_err(|e| e.to_string())?;
        {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO chat_messages (id, chat_id, role, content, model, attachments_json, thoughts_json, tool_calls_json, plan_json, context_items_json, hidden, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![id, chat_id, role, content, model, att_json, thoughts_json, tools_json, plan_json, ctx_json, if hidden { 1 } else { 0 }, now],
            )
            .map_err(|e| e.to_string())?;
        }
        if !hidden {
            self.touch_chat_preview(chat_id, content, &attachments)?;
        }
        Ok(ChatMessage {
            id,
            chat_id: chat_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            model: model.map(str::to_string),
            attachments,
            thoughts,
            tool_calls,
            plan,
            context_items,
            hidden,
            created_at: now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chat_and_message_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let chat = db
            .create_chat(CreateChatReq {
                title: Some("Hello World".into()),
                model: Some("neon".into()),
                project_id: None,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(chat.title, "Hello World");

        db.create_message(&chat.id, "user", "First question", None, vec![])
            .unwrap();
        db.create_message(
                &chat.id,
                "assistant",
                "First answer",
                Some("neon"),
                vec![],
            )
            .unwrap();
        assert_eq!(db.list_messages(&chat.id).unwrap().len(), 2);
    }
}
