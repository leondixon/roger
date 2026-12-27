use super::media_snapshot;
use super::plan_change_summary::ChangeSummary;
use super::waits::finished_outcome_sql;
use super::types::{
    cap_text, coerce_markdown_mermaid_kind, normalize_annotation_kind, normalize_annotation_status, normalize_artifact_kind,
    normalize_decision_kind, AutonomyMode, ConflictResolution, OrchActivitySummary, OrchArtifact, OrchArtifactAnnotation,
    OrchArtifactRevision, OrchArtifactSideChat, OrchArtifactSideChatEdit, OrchArtifactSideChatMessage,
    OrchDecision, OrchDecisionChatMessage, OrchDecisionOption,
    OrchDecisionQuestion, OrchEventRecord, OrchLoopConfig, OrchLoopState, OrchPlanChange,
    OrchPlanReply, OrchPlanReplyQuote,
    OrchPlanSideChat, OrchPlanSideChatEdit, OrchQueuedMessage, OrchRoutingFeedback,
    OrchSideChatQuote, OrchStandaloneChat, OrchStandaloneChatMessage, OrchSuggestedAction,
    OrchTask, OrchTaskMessage, OrchTaskStatus,
};
use crate::coordination::work::extract_linear_keys;
use crate::db::Database;
use crate::models::{AttachedContextItem, Attachment, ToolCallRecord};
use crate::workspace::git_diff::MergeBlockerInfo;
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_TITLE_CHARS: usize = 200;
const MAX_GOAL_CHARS: usize = 24_000;
pub(crate) const MAX_SUMMARY_CHARS: usize = 8_000;
const MAX_ACTIVITY_CHARS: usize = 500;
const MAX_QUESTION_CHARS: usize = 4_000;
const MAX_ANSWER_CHARS: usize = 8_000;
const MAX_ARTIFACT_CONTENT_CHARS: usize = 512_000;
const MAX_ANNOTATION_BODY_CHARS: usize = 4_000;
pub(crate) const PLAN_REPLY_ID_PREFIX: &str = "oprep_";
pub(crate) const PLAN_SIDE_CHAT_ID_PREFIX: &str = "pschat_";
pub(crate) const ARTIFACT_SIDE_CHAT_ID_PREFIX: &str = "aschat_";
pub(crate) const STANDALONE_CHAT_ID_PREFIX: &str = "oschat_";

pub(crate) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

pub fn init_orchestrator_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS orch_tasks (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            goal TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'queued',
            project_id TEXT,
            branch TEXT,
            base_branch TEXT,
            worktree_path TEXT,
            agent_id TEXT NOT NULL DEFAULT 'claude',
            model TEXT NOT NULL DEFAULT 'opus-high',
            task_class TEXT,
            model_tier TEXT,
            work_key TEXT,
            parent_task_id TEXT,
            source_task_ids_json TEXT NOT NULL DEFAULT '[]',
            latest_summary TEXT NOT NULL DEFAULT '',
            current_activity TEXT,
            error TEXT,
            suggested_actions_json TEXT NOT NULL DEFAULT '[]',
            run_targets_json TEXT NOT NULL DEFAULT '[]',
            merge_queued INTEGER NOT NULL DEFAULT 0,
            merge_queued_strategy TEXT,
            merge_in_progress INTEGER NOT NULL DEFAULT 0,
            merged_at TEXT,
            acknowledged_at TEXT,
            merge_push_error TEXT,
            merge_blocker_json TEXT,
            conflict_resolution_json TEXT,
            files_changed INTEGER NOT NULL DEFAULT 0,
            pre_merge_status TEXT,
            auto_resumed_at TEXT,
            auto_resume_count INTEGER NOT NULL DEFAULT 0,
            ticket_number INTEGER,
            autonomy_mode TEXT NOT NULL DEFAULT 'off',
            loop_config_json TEXT,
            loop_state_json TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_tasks_updated
            ON orch_tasks(updated_at DESC);

        CREATE TABLE IF NOT EXISTS orch_ticket_counter (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            last INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS orch_task_messages (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            attachments_json TEXT NOT NULL DEFAULT '[]',
            thoughts_json TEXT NOT NULL DEFAULT '[]',
            tool_calls_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_task_messages_task_created
            ON orch_task_messages(task_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_queued_messages (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            content TEXT NOT NULL DEFAULT '',
            attachments_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_queued_messages_task_created
            ON orch_queued_messages(task_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_decisions (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            kind TEXT NOT NULL DEFAULT 'decision',
            title TEXT NOT NULL,
            question TEXT NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            options_json TEXT NOT NULL DEFAULT '[]',
            questions_json TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'pending',
            answer TEXT,
            outcome TEXT,
            created_at TEXT NOT NULL,
            resolved_at TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_orch_decisions_task_created
            ON orch_decisions(task_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_decision_chat_messages (
            id TEXT PRIMARY KEY,
            decision_id TEXT NOT NULL REFERENCES orch_decisions(id) ON DELETE CASCADE,
            question_id TEXT NOT NULL DEFAULT '',
            role TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            attachments_json TEXT NOT NULL DEFAULT '[]',
            thoughts_json TEXT NOT NULL DEFAULT '[]',
            tool_calls_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_decision_chat_scope
            ON orch_decision_chat_messages(decision_id, question_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_plan_replies (
            id TEXT PRIMARY KEY,
            decision_id TEXT NOT NULL REFERENCES orch_decisions(id) ON DELETE CASCADE,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            kind TEXT NOT NULL DEFAULT 'reply',
            title TEXT NOT NULL,
            quotes_json TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'open',
            working INTEGER NOT NULL DEFAULT 0,
            error TEXT,
            proposed_change_json TEXT,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_plan_replies_decision
            ON orch_plan_replies(decision_id, position);

        CREATE INDEX IF NOT EXISTS idx_orch_plan_replies_task
            ON orch_plan_replies(task_id);

        CREATE TABLE IF NOT EXISTS orch_plan_side_chats (
            id TEXT PRIMARY KEY,
            decision_id TEXT NOT NULL REFERENCES orch_decisions(id) ON DELETE CASCADE,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            title TEXT NOT NULL,
            highlight_text TEXT NOT NULL,
            section_heading TEXT,
            status TEXT NOT NULL DEFAULT 'open',
            model_override TEXT,
            draft_spec_markdown TEXT,
            draft_questions_json TEXT,
            edits_json TEXT NOT NULL DEFAULT '[]',
            conflict_note TEXT,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_plan_side_chats_decision
            ON orch_plan_side_chats(decision_id, position);

        CREATE INDEX IF NOT EXISTS idx_orch_plan_side_chats_task
            ON orch_plan_side_chats(task_id);

        CREATE TABLE IF NOT EXISTS orch_artifacts (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            decision_id TEXT,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            path TEXT,
            content TEXT,
            version INTEGER NOT NULL DEFAULT 1,
            updated_at TEXT NOT NULL DEFAULT '',
            edited_by_user INTEGER NOT NULL DEFAULT 0,
            metadata_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_artifacts_task_created
            ON orch_artifacts(task_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_artifact_revisions (
            id TEXT PRIMARY KEY,
            artifact_id TEXT NOT NULL REFERENCES orch_artifacts(id) ON DELETE CASCADE,
            version INTEGER NOT NULL,
            author TEXT NOT NULL DEFAULT 'agent',
            title TEXT NOT NULL,
            content TEXT,
            summary TEXT,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_artifact_revisions_artifact_ver
            ON orch_artifact_revisions(artifact_id, version DESC);

        CREATE TABLE IF NOT EXISTS orch_artifact_annotations (
            id TEXT PRIMARY KEY,
            artifact_id TEXT NOT NULL REFERENCES orch_artifacts(id) ON DELETE CASCADE,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            kind TEXT NOT NULL DEFAULT 'text',
            status TEXT NOT NULL DEFAULT 'open',
            body TEXT NOT NULL,
            quote TEXT,
            heading TEXT,
            line_start INTEGER,
            line_end INTEGER,
            variant_id TEXT,
            x_pct REAL,
            y_pct REAL,
            selector TEXT,
            element_label TEXT,
            viewport TEXT,
            attachments_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_artifact_annotations_artifact_created
            ON orch_artifact_annotations(artifact_id, created_at ASC);

        CREATE TABLE IF NOT EXISTS orch_artifact_side_chats (
            id TEXT PRIMARY KEY,
            artifact_id TEXT NOT NULL REFERENCES orch_artifacts(id) ON DELETE CASCADE,
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            title TEXT NOT NULL,
            anchor_kind TEXT NOT NULL DEFAULT 'general',
            anchor_json TEXT,
            status TEXT NOT NULL DEFAULT 'open',
            model_override TEXT,
            draft_content TEXT,
            edits_json TEXT NOT NULL DEFAULT '[]',
            conflict_note TEXT,
            sent_to_thread_at TEXT,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_artifact_side_chats_artifact
            ON orch_artifact_side_chats(artifact_id, position);

        CREATE INDEX IF NOT EXISTS idx_orch_artifact_side_chats_task
            ON orch_artifact_side_chats(task_id);

        CREATE TABLE IF NOT EXISTS orch_artifact_side_chat_messages (
            id TEXT PRIMARY KEY,
            chat_id TEXT NOT NULL REFERENCES orch_artifact_side_chats(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            attachments_json TEXT NOT NULL DEFAULT '[]',
            quotes_json TEXT NOT NULL DEFAULT '[]',
            thoughts_json TEXT NOT NULL DEFAULT '[]',
            tool_calls_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_artifact_side_chat_messages_chat
            ON orch_artifact_side_chat_messages(chat_id, created_at ASC);

        CREATE TABLE IF NOT EXISTS orch_standalone_chats (
            id TEXT PRIMARY KEY,
            project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
            title TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open',
            model_override TEXT,
            context_items_json TEXT NOT NULL DEFAULT '[]',
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS orch_standalone_chat_messages (
            id TEXT PRIMARY KEY,
            chat_id TEXT NOT NULL REFERENCES orch_standalone_chats(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            attachments_json TEXT NOT NULL DEFAULT '[]',
            thoughts_json TEXT NOT NULL DEFAULT '[]',
            tool_calls_json TEXT NOT NULL DEFAULT '[]',
            artifact_ids_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_standalone_chat_msgs
            ON orch_standalone_chat_messages(chat_id, created_at);

        CREATE TABLE IF NOT EXISTS orch_events (
            id TEXT PRIMARY KEY,
            event_type TEXT NOT NULL,
            task_id TEXT,
            payload_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_events_created
            ON orch_events(created_at DESC);

        CREATE INDEX IF NOT EXISTS idx_orch_events_task
            ON orch_events(task_id);

        CREATE TABLE IF NOT EXISTS orch_activity_summaries (
            task_id TEXT PRIMARY KEY REFERENCES orch_tasks(id) ON DELETE CASCADE,
            fingerprint TEXT NOT NULL,
            summary_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS orch_plan_change_summaries (
            artifact_id TEXT NOT NULL REFERENCES orch_artifacts(id) ON DELETE CASCADE,
            changes_hash TEXT NOT NULL,
            summary_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY(artifact_id, changes_hash)
        );

        CREATE TABLE IF NOT EXISTS orch_routing_feedback (
            id TEXT PRIMARY KEY,
            task_id TEXT,
            task_title TEXT NOT NULL,
            prompt_snippet TEXT NOT NULL DEFAULT '',
            project_id TEXT,
            project_name TEXT,
            actual_agent_id TEXT NOT NULL,
            actual_model TEXT NOT NULL,
            actual_tier TEXT,
            actual_task_class TEXT,
            expected_agent_id TEXT,
            expected_model TEXT,
            expected_tier TEXT,
            reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_routing_feedback_created
            ON orch_routing_feedback(created_at DESC);

        CREATE TABLE IF NOT EXISTS slack_threads (
            id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            channel_label TEXT NOT NULL,
            channel_kind TEXT NOT NULL,
            thread_ts TEXT NOT NULL,
            task_id TEXT,
            work_key TEXT,
            subject TEXT NOT NULL,
            permalink TEXT,
            last_read_ts TEXT,
            last_added_ts TEXT,
            last_reply_at TEXT,
            unread_count INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_slack_threads_direct
            ON slack_threads(channel_id) WHERE channel_kind IN ('dm', 'group_dm');

        CREATE UNIQUE INDEX IF NOT EXISTS idx_slack_threads_root
            ON slack_threads(channel_id, thread_ts) WHERE channel_kind NOT IN ('dm', 'group_dm');
        ",
    )
    .map_err(|e| format!("init orchestrator tables: {e}"))?;

    // Migrate existing orch_task_messages tables that predate attachments_json.
    let mut stmt = conn
        .prepare("PRAGMA table_info(orch_task_messages)")
        .map_err(|e| format!("inspect orch_task_messages: {e}"))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_task_messages columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_task_messages columns: {e}"))?;
    if !cols.iter().any(|c| c == "attachments_json") {
        conn.execute(
            "ALTER TABLE orch_task_messages ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_task_messages.attachments_json: {e}"))?;
    }

    let mut ann_stmt = conn
        .prepare("PRAGMA table_info(orch_artifact_annotations)")
        .map_err(|e| format!("inspect orch_artifact_annotations: {e}"))?;
    let ann_cols: Vec<String> = ann_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_artifact_annotations columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_artifact_annotations columns: {e}"))?;
    if !ann_cols.iter().any(|c| c == "attachments_json") {
        conn.execute(
            "ALTER TABLE orch_artifact_annotations ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_artifact_annotations.attachments_json: {e}"))?;
    }

    // Migrate existing orch_tasks tables that predate base_branch.
    let mut task_stmt = conn
        .prepare("PRAGMA table_info(orch_tasks)")
        .map_err(|e| format!("inspect orch_tasks: {e}"))?;
    let task_cols: Vec<String> = task_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_tasks columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_tasks columns: {e}"))?;
    if !task_cols.iter().any(|c| c == "base_branch") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN base_branch TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.base_branch: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "suggested_actions_json") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN suggested_actions_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.suggested_actions_json: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "run_targets_json") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN run_targets_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.run_targets_json: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_queued") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN merge_queued INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.merge_queued: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_queued_strategy") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN merge_queued_strategy TEXT",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.merge_queued_strategy: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_in_progress") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN merge_in_progress INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.merge_in_progress: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merged_at") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN merged_at TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.merged_at: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "acknowledged_at") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN acknowledged_at TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.acknowledged_at: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_push_error") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN merge_push_error TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.merge_push_error: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_blocker_json") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN merge_blocker_json TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.merge_blocker_json: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "conflict_resolution_json") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN conflict_resolution_json TEXT",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.conflict_resolution_json: {e}"))?;
    }
    for column in ["preferred_agent_id", "preferred_model"] {
        if !task_cols.iter().any(|c| c == column) {
            conn.execute(&format!("ALTER TABLE orch_tasks ADD COLUMN {column} TEXT"), [])
                .map_err(|e| format!("migrate orch_tasks.{column}: {e}"))?;
        }
    }
    if !task_cols.iter().any(|c| c == "task_class") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN task_class TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.task_class: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "model_tier") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN model_tier TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.model_tier: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "work_key") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN work_key TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.work_key: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "files_changed") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN files_changed INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.files_changed: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "pre_merge_status") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN pre_merge_status TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.pre_merge_status: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "auto_resumed_at") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN auto_resumed_at TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.auto_resumed_at: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "auto_resume_count") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN auto_resume_count INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.auto_resume_count: {e}"))?;
    }

    for column in [
        "block_note",
        "held_prompt",
        "queue_reason",
        "queued_start",
        "compute_paused_at",
        "loop_config_json",
        "loop_state_json",
        "node_id",
        "requested_node_id",
        "remote_branch_sha",
    ] {
        if !task_cols.iter().any(|c| c == column) {
            conn.execute(&format!("ALTER TABLE orch_tasks ADD COLUMN {column} TEXT"), [])
                .map_err(|e| format!("migrate orch_tasks.{column}: {e}"))?;
        }
    }

    if !task_cols.iter().any(|c| c == "parent_task_id") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN parent_task_id TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.parent_task_id: {e}"))?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_orch_tasks_parent ON orch_tasks(parent_task_id);",
    )
    .map_err(|e| format!("index orch_tasks.parent_task_id: {e}"))?;

    if !task_cols.iter().any(|c| c == "ticket_number") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN ticket_number INTEGER", [])
            .map_err(|e| format!("migrate orch_tasks.ticket_number: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "autonomy_mode") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN autonomy_mode TEXT NOT NULL DEFAULT 'off'",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.autonomy_mode: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "source_task_ids_json") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN source_task_ids_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.source_task_ids_json: {e}"))?;
    }
    // why: a trigger also numbers rows inserted by an older build that shares this database file.
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         INSERT OR IGNORE INTO orch_ticket_counter (id, last) VALUES (1, 0);
         UPDATE orch_ticket_counter
            SET last = max(last, (SELECT COALESCE(max(ticket_number), 0) FROM orch_tasks));
         UPDATE orch_tasks
            SET ticket_number = (SELECT last FROM orch_ticket_counter) + unnumbered.position
           FROM (SELECT rowid AS task_rowid, row_number() OVER (ORDER BY created_at, rowid) AS position
                 FROM orch_tasks WHERE ticket_number IS NULL) AS unnumbered
          WHERE orch_tasks.rowid = unnumbered.task_rowid;
         UPDATE orch_ticket_counter
            SET last = max(last, (SELECT COALESCE(max(ticket_number), 0) FROM orch_tasks));
         CREATE UNIQUE INDEX IF NOT EXISTS idx_orch_tasks_ticket_number ON orch_tasks(ticket_number);
         CREATE TRIGGER IF NOT EXISTS trg_orch_tasks_ticket_number
         AFTER INSERT ON orch_tasks WHEN NEW.ticket_number IS NULL
         BEGIN
             UPDATE orch_ticket_counter SET last = last + 1;
             UPDATE orch_tasks SET ticket_number = (SELECT last FROM orch_ticket_counter)
             WHERE rowid = NEW.rowid;
         END;
         COMMIT;",
    )
    .map_err(|e| format!("number orch_tasks tickets: {e}"))?;
    super::waits::init_table(conn)?;
    super::home::init(conn)?;

    // Migrate existing orch_decisions tables that predate kind / questions_json.
    let mut dec_stmt = conn
        .prepare("PRAGMA table_info(orch_decisions)")
        .map_err(|e| format!("inspect orch_decisions: {e}"))?;
    let dec_cols: Vec<String> = dec_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_decisions columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_decisions columns: {e}"))?;
    if !dec_cols.iter().any(|c| c == "kind") {
        conn.execute(
            "ALTER TABLE orch_decisions ADD COLUMN kind TEXT NOT NULL DEFAULT 'decision'",
            [],
        )
        .map_err(|e| format!("migrate orch_decisions.kind: {e}"))?;
    }
    if !dec_cols.iter().any(|c| c == "questions_json") {
        conn.execute(
            "ALTER TABLE orch_decisions ADD COLUMN questions_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_decisions.questions_json: {e}"))?;
    }
    if !dec_cols.iter().any(|c| c == "outcome") {
        // One transaction, so an interrupted start cannot leave the column without its backfill.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE orch_decisions ADD COLUMN outcome TEXT;
             UPDATE orch_decisions SET outcome = CASE WHEN EXISTS (
                     SELECT 1 FROM orch_task_messages m
                     WHERE m.task_id = orch_decisions.task_id AND m.role = 'user'
                       AND instr(m.content, 'Plan revision requested for') > 0
                       AND instr(m.content, orch_decisions.id) > 0
                 ) THEN 'revise' ELSE 'approve' END
             WHERE kind = 'plan' AND status = 'resolved';
             COMMIT;",
        )
        .map_err(|e| format!("migrate orch_decisions.outcome: {e}"))?;
    }

    // Migrate existing orch_artifacts tables that predate versioning & metadata columns.
    let mut art_stmt = conn
        .prepare("PRAGMA table_info(orch_artifacts)")
        .map_err(|e| format!("inspect orch_artifacts: {e}"))?;
    let art_cols: Vec<String> = art_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_artifacts columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_artifacts columns: {e}"))?;
    if !art_cols.iter().any(|c| c == "version") {
        conn.execute(
            "ALTER TABLE orch_artifacts ADD COLUMN version INTEGER NOT NULL DEFAULT 1",
            [],
        )
        .map_err(|e| format!("migrate orch_artifacts.version: {e}"))?;
    }
    if !art_cols.iter().any(|c| c == "updated_at") {
        conn.execute(
            "ALTER TABLE orch_artifacts ADD COLUMN updated_at TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| format!("migrate orch_artifacts.updated_at: {e}"))?;
    }
    if !art_cols.iter().any(|c| c == "edited_by_user") {
        conn.execute(
            "ALTER TABLE orch_artifacts ADD COLUMN edited_by_user INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_artifacts.edited_by_user: {e}"))?;
    }
    if !art_cols.iter().any(|c| c == "metadata_json") {
        conn.execute(
            "ALTER TABLE orch_artifacts ADD COLUMN metadata_json TEXT NOT NULL DEFAULT '{}'",
            [],
        )
        .map_err(|e| format!("migrate orch_artifacts.metadata_json: {e}"))?;
    }
    conn.execute(
        "UPDATE orch_artifacts SET updated_at = created_at WHERE updated_at = ''",
        [],
    )
    .map_err(|e| format!("backfill orch_artifacts.updated_at: {e}"))?;
    Ok(())
}

fn opt_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn row_to_task(r: &Row<'_>) -> rusqlite::Result<OrchTask> {
    let status_str: String = r.get(3)?;
    let status = OrchTaskStatus::parse(&status_str).unwrap_or(OrchTaskStatus::Queued);
    let suggested_actions_json: String = r.get(15)?;
    let merge_queued_int: i64 = r.get(16)?;
    let merge_in_progress_int: i64 = r.get(18)?;
    let merge_blocker_json: Option<String> = r.get(27)?;
    let conflict_resolution_json: Option<String> = r.get(28)?;
    let blocked_by_json: String = r.get(30)?;
    let queued_messages_json: String = r.get(38)?;
    let run_targets_json: String = r.get::<_, Option<String>>(43)?.unwrap_or_default();
    let loop_config_json: Option<String> = r.get(44)?;
    let loop_state_json: Option<String> = r.get(45)?;
    let source_task_ids_json: String = r.get::<_, Option<String>>(50)?.unwrap_or_default();
    Ok(OrchTask {
        id: r.get(0)?,
        title: r.get(1)?,
        goal: r.get(2)?,
        status,
        project_id: r.get(4)?,
        branch: r.get(5)?,
        base_branch: r.get(6)?,
        worktree_path: r.get(7)?,
        agent_id: r.get(8)?,
        model: r.get(9)?,
        task_class: r.get(10)?,
        model_tier: r.get(11)?,
        latest_summary: r.get(12)?,
        current_activity: r.get(13)?,
        error: r.get(14)?,
        suggested_actions: serde_json::from_str(&suggested_actions_json).unwrap_or_default(),
        run_targets: serde_json::from_str(&run_targets_json).unwrap_or_default(),
        merge_queued: merge_queued_int != 0,
        merge_queued_strategy: r.get(17)?,
        merge_in_progress: merge_in_progress_int != 0,
        merged_at: r.get(19)?,
        acknowledged_at: r.get(20)?,
        merge_push_error: r.get(21)?,
        created_at: r.get(22)?,
        updated_at: r.get(23)?,
        work_key: r.get(24)?,
        auto_resumed_at: r.get(25)?,
        auto_resume_count: r.get(26)?,
        merge_blocker: merge_blocker_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        conflict_resolution: conflict_resolution_json
            .and_then(|raw| serde_json::from_str(&raw).ok()),
        work_stage: r.get(29)?,
        blocked_by: serde_json::from_str(&blocked_by_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(30, rusqlite::types::Type::Text, e.into())
        })?,
        block_note: r.get(31)?,
        changed_code: r.get(32)?,
        parent_task_id: r.get(33)?,
        source_task_ids: serde_json::from_str(&source_task_ids_json).unwrap_or_default(),
        unfinished_subthreads: r.get(34)?,
        waits_held: r.get(35)?,
        preferred_agent_id: r.get(36)?,
        preferred_model: r.get(37)?,
        queued_messages: serde_json::from_str(&queued_messages_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(38, rusqlite::types::Type::Text, e.into())
        })?,
        queue_reason: r.get(39)?,
        ticket_number: r.get(40)?,
        compute_paused_at: r.get(41)?,
        autonomy_mode: AutonomyMode::from_str_lossy(
            &r.get::<_, Option<String>>(42)?.unwrap_or_default(),
        ),
        loop_config: loop_config_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        loop_state: loop_state_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        node_id: r.get(46)?,
        requested_node_id: r.get(47)?,
        remote_branch_sha: r.get(48)?,
        node_name: r.get(49)?,
    })
}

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

const DECISION_COLS: &str = "id, task_id, kind, title, question, summary, options_json, questions_json, status, answer, created_at, resolved_at, outcome";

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

const ARTIFACT_COLS: &str =
    "id, task_id, decision_id, kind, title, path, content, version, updated_at, edited_by_user, metadata_json, created_at";

fn row_to_artifact(r: &Row<'_>) -> rusqlite::Result<OrchArtifact> {
    let created_at: String = r.get(11)?;
    let updated_raw: String = r.get(8)?;
    let updated_at = if updated_raw.trim().is_empty() {
        created_at.clone()
    } else {
        updated_raw
    };
    let edited_int: i64 = r.get(9)?;
    let metadata_json: String = r.get(10)?;
    let metadata: Value = serde_json::from_str(&metadata_json).unwrap_or_else(|_| json!({}));
    Ok(OrchArtifact {
        id: r.get(0)?,
        task_id: r.get(1)?,
        decision_id: r.get(2)?,
        kind: r.get(3)?,
        title: r.get(4)?,
        path: r.get(5)?,
        content: r.get(6)?,
        version: r.get::<_, i64>(7)?.max(1),
        updated_at,
        edited_by_user: edited_int != 0,
        metadata: if metadata.is_object() {
            metadata
        } else {
            json!({})
        },
        created_at,
    })
}

fn row_to_artifact_revision(r: &Row<'_>) -> rusqlite::Result<OrchArtifactRevision> {
    Ok(OrchArtifactRevision {
        id: r.get(0)?,
        artifact_id: r.get(1)?,
        version: r.get(2)?,
        author: r.get(3)?,
        title: r.get(4)?,
        content: r.get(5)?,
        summary: r.get(6)?,
        created_at: r.get(7)?,
    })
}

const ANNOTATION_COLS: &str = "id, artifact_id, task_id, kind, status, body, quote, heading, line_start, line_end, variant_id, x_pct, y_pct, selector, element_label, viewport, created_at, updated_at, attachments_json";

fn row_to_annotation(r: &Row<'_>) -> rusqlite::Result<OrchArtifactAnnotation> {
    let attachments_json: String = r.get(18)?;
    Ok(OrchArtifactAnnotation {
        id: r.get(0)?,
        artifact_id: r.get(1)?,
        task_id: r.get(2)?,
        kind: r.get(3)?,
        status: r.get(4)?,
        body: r.get(5)?,
        quote: r.get(6)?,
        heading: r.get(7)?,
        line_start: r.get(8)?,
        line_end: r.get(9)?,
        variant_id: r.get(10)?,
        x_pct: r.get(11)?,
        y_pct: r.get(12)?,
        selector: r.get(13)?,
        element_label: r.get(14)?,
        viewport: r.get(15)?,
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}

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

#[derive(Debug, Clone, Default)]
pub struct CreateOrchTaskParams {
    pub title: String,
    pub goal: String,
    pub project_id: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub agent_id: String,
    pub model: String,
    pub task_class: Option<String>,
    pub model_tier: Option<String>,
    pub work_key: Option<String>,
    pub allow_duplicate_work_key: bool,
    pub parent_task_id: Option<String>,
    pub source_task_ids: Vec<String>,
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateOrchTaskParams {
    pub status: Option<OrchTaskStatus>,
    pub agent_id: Option<String>,
    pub model: Option<String>,
    pub preferred_agent_id: Option<Option<String>>,
    pub preferred_model: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(class) or None to clear.
    pub task_class: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(tier) or None to clear.
    pub model_tier: Option<Option<String>>,
    pub latest_summary: Option<String>,
    /// Outer Option = whether to update; inner Option = Some(text) or None to clear.
    pub current_activity: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(err) or None to clear.
    pub error: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(branch) or None to clear.
    pub branch: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(base_branch) or None to clear.
    pub base_branch: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(path) or None to clear.
    pub worktree_path: Option<Option<String>>,
    pub suggested_actions: Option<Vec<OrchSuggestedAction>>,
    pub run_targets: Option<Vec<crate::models::RunCommandSpec>>,
    pub merge_queued: Option<bool>,
    /// Outer Option = whether to update; inner Option = Some(strategy) or None to clear.
    pub merge_queued_strategy: Option<Option<String>>,
    pub merge_in_progress: Option<bool>,
    /// Outer Option = whether to update; inner Option = Some(rfc3339) or None to clear.
    pub merged_at: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(rfc3339) or None to clear.
    pub acknowledged_at: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(err) or None to clear.
    pub merge_push_error: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(rfc3339) or None to clear.
    pub auto_resumed_at: Option<Option<String>>,
    pub auto_resume_count: Option<i64>,
    /// Outer Option = whether to update; inner Option = Some(blocker) or None to clear.
    pub merge_blocker: Option<Option<MergeBlockerInfo>>,
    /// Outer Option = whether to update; inner Option = Some(resolution) or None to clear.
    pub conflict_resolution: Option<Option<ConflictResolution>>,
    pub compute_paused_at: Option<Option<String>>,
    pub autonomy_mode: Option<AutonomyMode>,
    pub loop_config: Option<Option<OrchLoopConfig>>,
    pub loop_state: Option<Option<OrchLoopState>>,
    pub node_id: Option<Option<String>>,
    pub requested_node_id: Option<Option<String>>,
    pub remote_branch_sha: Option<Option<String>>,
    pub preserve_updated_at: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CreateOrchArtifactParams {
    pub task_id: String,
    pub decision_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub path: Option<String>,
    pub content: Option<String>,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateOrchArtifactParams {
    pub title: Option<String>,
    pub content: Option<String>,
    pub metadata: Option<Value>,
    pub author: String,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateOrchAnnotationParams {
    pub artifact_id: String,
    pub task_id: String,
    pub kind: Option<String>,
    pub body: String,
    pub quote: Option<String>,
    pub heading: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub variant_id: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub selector: Option<String>,
    pub element_label: Option<String>,
    pub viewport: Option<String>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateOrchAnnotationParams {
    pub body: Option<String>,
    pub attachments: Option<Vec<Attachment>>,
    pub status: Option<String>,
}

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

/// why: for `changed_code`, agents that edit through the shell or a subagent never set `files_changed`, so an
/// approved plan or a build class counts too.
const TASK_COLS: &str = concat!("id, title, goal, status, project_id, branch, base_branch, worktree_path, agent_id, model, task_class, model_tier, latest_summary, current_activity, error, suggested_actions_json, merge_queued, merge_queued_strategy, merge_in_progress, merged_at, acknowledged_at, merge_push_error, created_at, updated_at, work_key, auto_resumed_at, auto_resume_count, merge_blocker_json, conflict_resolution_json,
    COALESCE(
        (SELECT CASE
                    WHEN d.status = 'pending' OR (d.status = 'resolved' AND d.outcome = 'revise') THEN 'planning'
                    WHEN d.status = 'resolved' AND d.outcome = 'approve' THEN 'building'
                END
         FROM orch_decisions d
         WHERE d.task_id = orch_tasks.id AND d.kind = 'plan'
         ORDER BY d.created_at DESC, d.rowid DESC LIMIT 1),
        CASE
            WHEN lower(COALESCE(task_class, '')) IN ('query', 'lookup', 'triage', 'audit', 'scout', 'research')
                THEN CASE WHEN files_changed THEN 'building' ELSE 'research' END
            WHEN lower(COALESCE(task_class, '')) IN ('spec', 'plan', 'architecture') THEN 'planning'
            ELSE 'building'
        END
    ),
    (SELECT json_group_array(json_object(
                'task_id', w.waits_for_id, 'title', w.waits_for_title,
                'kind', CASE WHEN w.rule = 'linear_settled' THEN 'linear' ELSE 'thread' END,
                'outcome', w.outcome,
                'created_at', w.created_at, 'resolved_at', w.released_at))
     FROM (SELECT * FROM orch_task_waits
           WHERE task_id = orch_tasks.id AND rule IN ('settled', 'linear_settled')
           ORDER BY created_at, rowid) w),
    block_note,
    (files_changed
        OR lower(COALESCE(task_class, '')) IN ('build', 'implementation', 'implement', 'complex_fix', 'complex', 'writer')
        OR EXISTS (SELECT 1 FROM orch_decisions d
                   WHERE d.task_id = orch_tasks.id AND d.kind = 'plan'
                     AND d.status = 'resolved' AND d.outcome = 'approve')),
    parent_task_id,
    (SELECT COUNT(*) FROM orch_task_waits w LEFT JOIN orch_tasks t ON t.id = w.waits_for_id
     WHERE w.task_id = orch_tasks.id AND w.rule = 'finished' AND w.released_at IS NULL
       AND ", finished_outcome_sql!(), " IS NULL),
    EXISTS (SELECT 1 FROM orch_task_waits w
            WHERE w.task_id = orch_tasks.id AND w.rule = 'finished' AND w.released_at IS NULL AND w.held),
    preferred_agent_id, preferred_model,
    (SELECT json_group_array(json_object(
                'id', q.id, 'task_id', q.task_id, 'content', q.content,
                'attachments', json(q.attachments_json),
                'created_at', q.created_at, 'updated_at', q.updated_at))
     FROM (SELECT * FROM orch_queued_messages
           WHERE task_id = orch_tasks.id
           ORDER BY created_at, rowid) q),
    queue_reason,
    ticket_number,
    compute_paused_at,
    autonomy_mode,
    run_targets_json,
    loop_config_json,
    loop_state_json,
    node_id,
    requested_node_id,
    remote_branch_sha,
    (SELECT w.name FROM worker_nodes w WHERE w.id = orch_tasks.node_id LIMIT 1),
    source_task_ids_json");

/// An item stays held until its thread is merged, accepted, cancelled, or deleted.
const ACTIVE_ASSIGNMENT: &str = "work_key IS NOT NULL AND status != 'cancelled' AND merged_at IS NULL AND acknowledged_at IS NULL";

fn ensure_work_key_free(
    conn: &Connection,
    key: &str,
    except_task_id: Option<&str>,
) -> Result<(), String> {
    let holder: Option<(String, String)> = conn
        .query_row(
            &format!(
                "SELECT id, title FROM orch_tasks WHERE work_key = ?1 AND id != ?2 AND {ACTIVE_ASSIGNMENT} LIMIT 1"
            ),
            params![key, except_task_id.unwrap_or("")],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    match holder {
        Some((id, title)) => {
            let item = if key.contains('/') { "This item" } else { key };
            Err(format!("{item} is already assigned to \"{title}\" ({id})"))
        }
        None => Ok(()),
    }
}

pub fn check_work_key_free(
    db: &Database,
    key: &str,
    except_task_id: Option<&str>,
) -> Result<(), String> {
    db.with_conn(|conn| ensure_work_key_free(conn, key, except_task_id))
}

/// Assign an item to an existing thread, replacing whatever it held before.
pub fn claim_work_key(db: &Database, task_id: &str, key: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        ensure_work_key_free(conn, key, Some(task_id))?;
        conn.execute(
            "UPDATE orch_tasks SET work_key = ?1 WHERE id = ?2",
            params![key, task_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

pub fn clear_work_key(db: &Database, task_id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET work_key = NULL WHERE id = ?1",
            params![task_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

pub fn list_active_assignments(db: &Database) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks WHERE {ACTIVE_ASSIGNMENT} ORDER BY created_at DESC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_task)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn set_queue_reason(db: &Database, task_id: &str, reason: Option<&str>) -> Result<(), String> {
    let cleaned = opt_trimmed(reason).map(|s| cap_text(&s, 240));
    let now = now_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET queue_reason = ?1, updated_at = ?2, queued_start = CASE WHEN ?1 IS NULL THEN NULL ELSE queued_start END, compute_paused_at = CASE WHEN ?1 IS NULL THEN NULL ELSE compute_paused_at END WHERE id = ?3",
            params![cleaned, now, task_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueuedStart {
    pub attachments: Vec<Attachment>,
    pub restart_resume: bool,
}

pub fn set_queued_start(db: &Database, task_id: &str, start: &QueuedStart) -> Result<(), String> {
    let json = serde_json::to_string(start).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET queued_start = ?2 WHERE id = ?1",
            params![task_id, json],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn queued_start(db: &Database, task_id: &str) -> Result<Option<QueuedStart>, String> {
    let json: Option<String> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT queued_start FROM orch_tasks WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(|e| e.to_string())
    })?;
    json.map(|raw| {
        serde_json::from_str(&raw)
            .map_err(|e| format!("unreadable queued start of {task_id}: {e}"))
    })
    .transpose()
}

pub fn list_queued_start_ids(db: &Database) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare("SELECT id FROM orch_tasks WHERE status = 'queued' AND queued_start IS NOT NULL")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn running_by_node(db: &Database) -> Result<HashMap<String, usize>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT node_id, COUNT(*) FROM orch_tasks
                 WHERE node_id IS NOT NULL AND node_id != '' AND status IN (?1, ?2)
                 GROUP BY node_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![
                    OrchTaskStatus::Running.as_str(),
                    OrchTaskStatus::NeedsApproval.as_str()
                ],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize)),
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    })
}

pub fn list_compute_queued_tasks(db: &Database) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks WHERE status = 'queued' AND queue_reason IS NOT NULL ORDER BY CASE WHEN compute_paused_at IS NOT NULL THEN 0 ELSE 1 END ASC, compute_paused_at ASC, created_at ASC, rowid ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_task)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn count_compute_queued_tasks(db: &Database) -> usize {
    db.with_conn(|conn| {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM orch_tasks WHERE status = 'queued' AND queue_reason IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(count.max(0) as usize)
    })
    .unwrap_or(0)
}

pub fn count_compute_paused_tasks(db: &Database) -> usize {
    db.with_conn(|conn| {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM orch_tasks WHERE status = 'queued' AND compute_paused_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(count.max(0) as usize)
    })
    .unwrap_or(0)
}

/// Every thread ever given a key under `prefix`, newest first, closed ones included.
pub fn project_prefix_map(db: &Database) -> HashMap<String, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare("SELECT id, ticket_prefix FROM projects")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        for row in rows {
            if let Ok((id, prefix)) = row {
                let normalized = crate::ticket_prefix::normalize_ticket_prefix(&prefix);
                if !normalized.is_empty() {
                    map.insert(id, normalized);
                }
            }
        }
        Ok(map)
    })
    .unwrap_or_default()
}

pub fn format_internal_ticket_id(
    task: &OrchTask,
    prefixes: &HashMap<String, String>,
) -> Option<String> {
    if task.ticket_number <= 0 {
        return None;
    }
    let prefix = task
        .project_id
        .as_deref()
        .and_then(|pid| prefixes.get(pid))
        .filter(|p| !p.is_empty())
        .map(String::as_str)
        .unwrap_or(crate::ticket_prefix::RESERVED_FALLBACK_PREFIX);
    Some(format!("{prefix}-{}", task.ticket_number))
}

pub fn assigned_issue_key(task: &OrchTask) -> Option<&str> {
    task.work_key
        .as_deref()
        .filter(|k| !k.is_empty() && !k.contains('/'))
}

pub fn resolved_ticket_id(
    task: &OrchTask,
    prefixes: &HashMap<String, String>,
) -> Option<String> {
    assigned_issue_key(task)
        .map(str::to_string)
        .or_else(|| format_internal_ticket_id(task, prefixes))
}

pub fn parse_internal_ticket_id(raw: &str) -> Option<(String, i64)> {
    let normalized = raw.trim().to_ascii_uppercase();
    let (prefix, num_str) = normalized.split_once('-')?;
    let valid_prefix = prefix == crate::ticket_prefix::RESERVED_FALLBACK_PREFIX
        || crate::ticket_prefix::is_valid_ticket_prefix(prefix);
    if !valid_prefix {
        return None;
    }
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = num_str.parse::<i64>().ok()?;
    (num > 0).then(|| (prefix.to_string(), num))
}

pub fn find_task_by_internal_ticket_id(
    db: &Database,
    raw: &str,
) -> Result<Option<OrchTask>, String> {
    let Some((prefix, num)) = parse_internal_ticket_id(raw) else {
        return Ok(None);
    };
    let expected = format!("{prefix}-{num}");
    let maybe_task = db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {TASK_COLS} FROM orch_tasks WHERE ticket_number = ?1 LIMIT 1"),
            params![num],
            row_to_task,
        )
        .optional()
        .map_err(|e| e.to_string())
    })?;
    let Some(task) = maybe_task else {
        return Ok(None);
    };
    let prefixes = project_prefix_map(db);
    if format_internal_ticket_id(&task, &prefixes).as_deref() == Some(expected.as_str()) {
        Ok(Some(task))
    } else {
        Ok(None)
    }
}

pub fn list_tasks_by_work_key_prefix(db: &Database, prefix: &str) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks WHERE substr(work_key, 1, length(?1)) = ?1 ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![prefix], row_to_task)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn normalize_work_key(raw: &str) -> Result<String, String> {
    match extract_linear_keys(raw).as_slice() {
        [key] => Ok(key.clone()),
        _ => Err(format!(
            "Invalid work_key '{}': expected one Linear issue key such as ABC-123",
            raw.trim()
        )),
    }
}

/// Agents often omit `work_key`, so fall back to a key in the label of a Linear next step.
fn suggested_action_work_key(act: &OrchSuggestedAction) -> Option<String> {
    if let Some(raw) = act.work_key.as_deref() {
        return normalize_work_key(raw).ok();
    }
    if !act.prompt.to_ascii_lowercase().contains("linear") {
        return None;
    }
    normalize_work_key(&act.label).ok()
}

fn sanitize_suggested_actions(raw: Vec<OrchSuggestedAction>) -> Vec<OrchSuggestedAction> {
    let mut seen_ids = HashSet::new();
    let mut actions: Vec<OrchSuggestedAction> = raw
        .into_iter()
        .take(8)
        .filter_map(|act| {
            let label = cap_text(&act.label, 120);
            let prompt = cap_text(&act.prompt, 4_000);
            if label.is_empty() || prompt.is_empty() {
                return None;
            }
            let work_key = suggested_action_work_key(&act);
            let mut id = cap_text(&act.id, 64);
            if id.is_empty() || !seen_ids.insert(id.clone()) {
                id = format!("act_{}", Uuid::new_v4().simple());
            }
            let kind = match act.kind.trim().to_ascii_lowercase().as_str() {
                "research" => "research".to_string(),
                "run" => "run".to_string(),
                // Only an explicit "run" may skip the plan.
                _ => "plan".to_string(),
            };
            Some(OrchSuggestedAction {
                id,
                label,
                description: opt_trimmed(act.description.as_deref())
                    .map(|d| cap_text(&d, 260)),
                prompt,
                kind,
                work_key,
                project_id: opt_trimmed(act.project_id.as_deref()),
            })
        })
        .collect();

    // Two next steps on one issue must both stay startable, so neither reserves the issue.
    let keys: Vec<Option<String>> = actions.iter().map(|a| a.work_key.clone()).collect();
    for act in &mut actions {
        if act.work_key.is_some() && keys.iter().filter(|k| **k == act.work_key).count() > 1 {
            act.work_key = None;
        }
    }
    actions
}

pub fn create_task(db: &Database, p: CreateOrchTaskParams) -> Result<OrchTask, String> {
    let title = cap_text(&p.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return Err("Task title cannot be empty".to_string());
    }
    let goal = cap_text(&p.goal, MAX_GOAL_CHARS);
    let agent_id = {
        let t = p.agent_id.trim();
        if t.is_empty() {
            "claude".to_string()
        } else {
            t.to_string()
        }
    };
    let model = {
        let t = p.model.trim();
        if t.is_empty() {
            "opus-high".to_string()
        } else {
            t.to_string()
        }
    };
    let project_id = opt_trimmed(p.project_id.as_deref());
    let branch = opt_trimmed(p.branch.as_deref());
    let base_branch = opt_trimmed(p.base_branch.as_deref());
    let worktree_path = opt_trimmed(p.worktree_path.as_deref());
    let task_class = opt_trimmed(p.task_class.as_deref()).map(|s| cap_text(&s, 64));
    let model_tier = opt_trimmed(p.model_tier.as_deref()).map(|s| cap_text(&s, 64));
    let work_key = opt_trimmed(p.work_key.as_deref());
    let parent_task_id = opt_trimmed(p.parent_task_id.as_deref());
    let mut seen_sources = HashSet::new();
    let source_task_ids: Vec<String> = p
        .source_task_ids
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen_sources.insert(s.clone()))
        .take(16)
        .collect();
    let source_task_ids_json =
        serde_json::to_string(&source_task_ids).unwrap_or_else(|_| "[]".to_string());
    let requested_node_id = opt_trimmed(p.requested_node_id.as_deref());
    let id = format!("otask_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let primary =
        super::fallback::primary_for_new_thread(db, &agent_id, &model, model_tier.as_deref());
    let (preferred_agent_id, preferred_model) = primary.map(|c| (c.agent, c.model)).unzip();

    db.with_conn(|conn| {
        if !p.allow_duplicate_work_key {
            if let Some(ref key) = work_key {
                ensure_work_key_free(conn, key, None)?;
            }
        }
        conn.execute(
            "INSERT INTO orch_tasks (id, title, goal, status, project_id, branch, base_branch, worktree_path, agent_id, model, task_class, model_tier, latest_summary, current_activity, error, suggested_actions_json, created_at, updated_at, work_key, parent_task_id, preferred_agent_id, preferred_model, requested_node_id, source_task_ids_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, '', NULL, NULL, '[]', ?13, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                id,
                title,
                goal,
                OrchTaskStatus::Queued.as_str(),
                project_id,
                branch,
                base_branch,
                worktree_path,
                agent_id,
                model,
                task_class,
                model_tier,
                now,
                work_key,
                parent_task_id,
                preferred_agent_id,
                preferred_model,
                requested_node_id,
                source_task_ids_json
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    get_task(db, &id)?.ok_or_else(|| format!("Task '{id}' vanished after insert"))
}

pub fn get_task(db: &Database, id: &str) -> Result<Option<OrchTask>, String> {
    db.with_conn(|conn| task_row(conn, id))
}

fn task_row(conn: &Connection, id: &str) -> Result<Option<OrchTask>, String> {
    conn.query_row(
        &format!("SELECT {TASK_COLS} FROM orch_tasks WHERE id = ?1"),
        params![id],
        row_to_task,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn list_subthreads(db: &Database, parent_task_id: &str) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks WHERE parent_task_id = ?1 ORDER BY created_at, rowid"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![parent_task_id], row_to_task)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

pub fn set_parent_task(
    db: &Database,
    id: &str,
    parent_task_id: Option<&str>,
) -> Result<Option<OrchTask>, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET parent_task_id = ?2 WHERE id = ?1",
            params![id, parent_task_id],
        )
        .map_err(|e| e.to_string())
    })?;
    get_task(db, id)
}

pub fn list_tasks(
    db: &Database,
    status_filter: Option<OrchTaskStatus>,
    project_id_filter: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks ORDER BY updated_at DESC, created_at DESC"
            ))
            .map_err(|e| e.to_string())?;
        let mut tasks = stmt
            .query_map([], row_to_task)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if let Some(st) = status_filter {
            tasks.retain(|t| t.status == st);
        }
        if let Some(pid) = opt_trimmed(project_id_filter) {
            tasks.retain(|t| t.project_id.as_deref() == Some(pid.as_str()));
        }
        if let Some(lim) = limit {
            tasks.truncate(lim);
        }
        Ok(tasks)
    })
}

pub fn update_task(
    db: &Database,
    id: &str,
    patch: UpdateOrchTaskParams,
) -> Result<Option<OrchTask>, String> {
    // why: the whole row is written back, so another writer must not get between read and write.
    db.with_conn(|conn| update_task_on(conn, id, patch))
}

fn update_task_on(
    conn: &Connection,
    id: &str,
    patch: UpdateOrchTaskParams,
) -> Result<Option<OrchTask>, String> {
    let Some(mut task) = task_row(conn, id)? else {
        return Ok(None);
    };
    let pre_merge_status = (patch.status == Some(OrchTaskStatus::Shipping)
        && task.status != OrchTaskStatus::Shipping)
        .then(|| task.status.as_str());
    if let Some(status) = patch.status {
        task.status = status;
    }
    if patch.agent_id.is_some() || patch.model.is_some() {
        task.preferred_agent_id = None;
        task.preferred_model = None;
    }
    if let Some(preferred) = patch.preferred_agent_id {
        task.preferred_agent_id = opt_trimmed(preferred.as_deref());
    }
    if let Some(preferred) = patch.preferred_model {
        task.preferred_model = opt_trimmed(preferred.as_deref());
    }
    if let Some(agent_id) = patch.agent_id {
        let trimmed = agent_id.trim();
        if !trimmed.is_empty() {
            task.agent_id = trimmed.to_string();
        }
    }
    if let Some(model) = patch.model {
        let trimmed = model.trim();
        if !trimmed.is_empty() {
            task.model = trimmed.to_string();
        }
    }
    if let Some(task_class) = patch.task_class {
        task.task_class = opt_trimmed(task_class.as_deref()).map(|s| cap_text(&s, 64));
    }
    if let Some(model_tier) = patch.model_tier {
        task.model_tier = opt_trimmed(model_tier.as_deref()).map(|s| cap_text(&s, 64));
    }
    if let Some(summary) = patch.latest_summary {
        let trimmed = summary.trim();
        task.latest_summary = if trimmed.chars().count() > MAX_SUMMARY_CHARS {
            super::runner::compact_outcome_fallback(trimmed, MAX_SUMMARY_CHARS)
        } else {
            trimmed.to_string()
        };
    }
    if let Some(activity) = patch.current_activity {
        task.current_activity = activity
            .as_deref()
            .map(|s| cap_text(s, MAX_ACTIVITY_CHARS))
            .filter(|s| !s.is_empty());
    }
    if let Some(err) = patch.error {
        task.error = err
            .as_deref()
            .map(|s| cap_text(s, MAX_SUMMARY_CHARS))
            .filter(|s| !s.is_empty());
    }
    if let Some(branch) = patch.branch {
        task.branch = opt_trimmed(branch.as_deref());
    }
    if let Some(base_branch) = patch.base_branch {
        task.base_branch = opt_trimmed(base_branch.as_deref());
    }
    if let Some(wt) = patch.worktree_path {
        task.worktree_path = opt_trimmed(wt.as_deref());
    }
    if let Some(actions) = patch.suggested_actions {
        task.suggested_actions = sanitize_suggested_actions(actions);
    }
    if let Some(targets) = patch.run_targets {
        task.run_targets = crate::models::sanitize_run_commands(targets);
    }
    if let Some(mq) = patch.merge_queued {
        task.merge_queued = mq;
        if !mq && patch.merge_queued_strategy.is_none() {
            task.merge_queued_strategy = None;
        }
    }
    if let Some(strat) = patch.merge_queued_strategy {
        task.merge_queued_strategy = opt_trimmed(strat.as_deref());
    }
    if let Some(in_prog) = patch.merge_in_progress {
        task.merge_in_progress = in_prog;
    }
    if let Some(merged_at) = patch.merged_at {
        task.merged_at = opt_trimmed(merged_at.as_deref());
    }
    if let Some(acknowledged_at) = patch.acknowledged_at {
        task.acknowledged_at = opt_trimmed(acknowledged_at.as_deref());
    }
    if let Some(push_err) = patch.merge_push_error {
        task.merge_push_error = push_err
            .as_deref()
            .map(|s| cap_text(s, MAX_SUMMARY_CHARS))
            .filter(|s| !s.is_empty());
    }
    if let Some(auto_resumed_at) = patch.auto_resumed_at {
        task.auto_resumed_at = opt_trimmed(auto_resumed_at.as_deref());
    }
    if let Some(count) = patch.auto_resume_count {
        task.auto_resume_count = count;
    }
    if let Some(blocker) = patch.merge_blocker {
        task.merge_blocker = blocker;
    }
    if let Some(resolution) = patch.conflict_resolution {
        task.conflict_resolution = resolution;
    }
    if let Some(compute_paused_at) = patch.compute_paused_at {
        task.compute_paused_at = opt_trimmed(compute_paused_at.as_deref());
    }
    if let Some(autonomy_mode) = patch.autonomy_mode {
        task.autonomy_mode = autonomy_mode;
    }
    if let Some(loop_config) = patch.loop_config {
        task.loop_config = loop_config;
    }
    if let Some(loop_state) = patch.loop_state {
        task.loop_state = loop_state;
    }
    if let Some(node_id) = patch.node_id {
        task.node_id = opt_trimmed(node_id.as_deref());
    }
    if let Some(requested_node_id) = patch.requested_node_id {
        task.requested_node_id = opt_trimmed(requested_node_id.as_deref());
    }
    if let Some(remote_branch_sha) = patch.remote_branch_sha {
        task.remote_branch_sha = opt_trimmed(remote_branch_sha.as_deref());
    }
    if matches!(
        task.status,
        OrchTaskStatus::Cancelled | OrchTaskStatus::Completed | OrchTaskStatus::Running | OrchTaskStatus::Failed
    ) {
        task.compute_paused_at = None;
    }
    if !patch.preserve_updated_at {
        task.updated_at = now_rfc3339();
    }
    let suggested_actions_json =
        serde_json::to_string(&task.suggested_actions).map_err(|e| e.to_string())?;
    let run_targets_json =
        serde_json::to_string(&task.run_targets).map_err(|e| e.to_string())?;
    let merge_blocker_json = to_optional_json(task.merge_blocker.as_ref())?;
    let conflict_resolution_json = to_optional_json(task.conflict_resolution.as_ref())?;
    let loop_config_json = to_optional_json(task.loop_config.as_ref())?;
    let loop_state_json = to_optional_json(task.loop_state.as_ref())?;

    conn.execute(
        "UPDATE orch_tasks
         SET status = ?1, agent_id = ?2, model = ?3, task_class = ?4, model_tier = ?5, latest_summary = ?6, current_activity = ?7, error = ?8, branch = ?9, base_branch = ?10, worktree_path = ?11, suggested_actions_json = ?12, merge_queued = ?13, merge_queued_strategy = ?14, merge_in_progress = ?15, merged_at = ?16, acknowledged_at = ?17, merge_push_error = ?18, updated_at = ?19, pre_merge_status = COALESCE(?21, pre_merge_status), auto_resumed_at = ?22, auto_resume_count = ?23, merge_blocker_json = ?24, conflict_resolution_json = ?25, preferred_agent_id = ?26, preferred_model = ?27, queued_start = CASE WHEN ?1 = 'cancelled' THEN NULL ELSE queued_start END, compute_paused_at = ?28, autonomy_mode = ?29, run_targets_json = ?30, loop_config_json = ?31, loop_state_json = ?32, node_id = ?33, requested_node_id = ?34, remote_branch_sha = ?35
         WHERE id = ?20",
        params![
            task.status.as_str(),
            task.agent_id,
            task.model,
            task.task_class,
            task.model_tier,
            task.latest_summary,
            task.current_activity,
            task.error,
            task.branch,
            task.base_branch,
            task.worktree_path,
            suggested_actions_json,
            if task.merge_queued { 1i64 } else { 0i64 },
            task.merge_queued_strategy,
            if task.merge_in_progress { 1i64 } else { 0i64 },
            task.merged_at,
            task.acknowledged_at,
            task.merge_push_error,
            task.updated_at,
            task.id,
            pre_merge_status,
            task.auto_resumed_at,
            task.auto_resume_count,
            merge_blocker_json,
            conflict_resolution_json,
            task.preferred_agent_id,
            task.preferred_model,
            task.compute_paused_at,
            task.autonomy_mode.as_str(),
            run_targets_json,
            loop_config_json,
            loop_state_json,
            task.node_id,
            task.requested_node_id,
            task.remote_branch_sha
        ],
    )
    .map_err(|e| e.to_string())?;
    // why: re-read so computed columns reflect the patch.
    task_row(conn, id)
}

pub fn set_block_note(db: &Database, id: &str, note: Option<&str>) -> Result<(), String> {
    let note = note.map(|n| cap_text(n, MAX_GOAL_CHARS));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET block_note = ?2 WHERE id = ?1",
            params![id, note],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

/// Keeps the first prompt of a thread that is created on hold.
pub fn hold_prompt(db: &Database, id: &str, prompt: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET held_prompt = ?2 WHERE id = ?1",
            params![id, prompt],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn held_prompt(db: &Database, id: &str) -> Result<Option<String>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT held_prompt FROM orch_tasks WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(|e| e.to_string())
    })
}

pub fn clear_hold(db: &Database, id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET block_note = NULL, held_prompt = NULL, queued_start = NULL WHERE id = ?1",
            params![id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn clear_auto_resume(db: &Database, id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET auto_resumed_at = NULL, auto_resume_count = 0 WHERE id = ?1",
            params![id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

fn to_optional_json<T: serde::Serialize>(value: Option<&T>) -> Result<Option<String>, String> {
    value
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())
}

/// Leaves `updated_at` alone: a background check must not reorder the thread list, and clients
/// check again whenever it changes.
pub fn set_merge_blocker(
    db: &Database,
    id: &str,
    blocker: Option<&MergeBlockerInfo>,
) -> Result<Option<OrchTask>, String> {
    let json = to_optional_json(blocker)?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET merge_blocker_json = ?2 WHERE id = ?1",
            params![id, json],
        )
        .map_err(|e| e.to_string())
    })?;
    get_task(db, id)
}

/// The status the thread had before it last became `shipping`.
pub fn pre_merge_status(db: &Database, id: &str) -> Result<Option<OrchTaskStatus>, String> {
    let raw: Option<String> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT pre_merge_status FROM orch_tasks WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(|e| e.to_string())
    })?;
    raw.map(|s| OrchTaskStatus::parse(&s)).transpose()
}

/// True when this is the first change recorded for the thread.
pub fn mark_files_changed(db: &Database, id: &str) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET files_changed = 1 WHERE id = ?1 AND files_changed = 0",
            params![id],
        )
        .map(|affected| affected > 0)
        .map_err(|e| e.to_string())
    })
}

pub fn reset_files_changed(db: &Database, id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET files_changed = 0 WHERE id = ?1",
            params![id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn delete_task(db: &Database, id: &str) -> Result<bool, String> {
    let artifacts = list_artifacts(db, Some(id))?;
    let deleted = db.with_conn(|conn| {
        let decision_ids: Vec<String> = conn
            .prepare("SELECT id FROM orch_decisions WHERE task_id = ?1")
            .ok()
            .and_then(|mut stmt| {
                stmt.query_map(params![id], |r| r.get::<_, String>(0))
                    .ok()
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();
        for did in &decision_ids {
            let prefix = format!("dchat_{did}__");
            let _ = conn.execute(
                "DELETE FROM acp_sessions WHERE substr(chat_id, 1, length(?1)) = ?1",
                params![prefix],
            );
            let _ = conn.execute(
                "DELETE FROM orch_decision_chat_messages WHERE decision_id = ?1",
                params![did],
            );
        }
        let _ = conn.execute(
            "DELETE FROM orch_task_messages WHERE task_id = ?1",
            params![id],
        );
        let _ = conn.execute(
            "DELETE FROM orch_queued_messages WHERE task_id = ?1",
            params![id],
        );
        let _ = conn.execute(
            "DELETE FROM orch_plan_replies WHERE task_id = ?1",
            params![id],
        );
        let _ = conn.execute("DELETE FROM orch_decisions WHERE task_id = ?1", params![id]);
        let _ = conn.execute(
            "DELETE FROM orch_artifact_annotations WHERE task_id = ?1",
            params![id],
        );
        let _ = conn.execute(
            "DELETE FROM orch_artifact_revisions WHERE artifact_id IN (SELECT id FROM orch_artifacts WHERE task_id = ?1)",
            params![id],
        );
        conn.execute(
            "DELETE FROM orch_plan_change_summaries WHERE artifact_id IN (SELECT id FROM orch_artifacts WHERE task_id = ?1)",
            params![id],
        )
        .map_err(|e| format!("delete plan change summaries: {e}"))?;
        let _ = conn.execute("DELETE FROM orch_artifacts WHERE task_id = ?1", params![id]);
        let _ = conn.execute(
            "DELETE FROM orch_activity_summaries WHERE task_id = ?1",
            params![id],
        );
        let _ = conn.execute("DELETE FROM acp_sessions WHERE chat_id = ?1", params![id]);
        conn.execute(
            "UPDATE slack_threads SET task_id = NULL WHERE task_id = ?1",
            params![id],
        )
        .map_err(|e| format!("unlink slack threads: {e}"))?;
        conn.execute("DELETE FROM orch_task_waits WHERE task_id = ?1", params![id])
            .map_err(|e| format!("delete waits: {e}"))?;
        let affected = conn
            .execute("DELETE FROM orch_tasks WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })?;
    if deleted {
        for artifact in &artifacts {
            media_snapshot::remove(db, &artifact.id);
        }
    }
    Ok(deleted)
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
    let role = match role {
        "user" | "assistant" => role.to_string(),
        other => return Err(format!("Invalid task message role '{other}'")),
    };
    let id = format!("omsg_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let attachments_json = serde_json::to_string(&attachments).map_err(|e| e.to_string())?;
    let thoughts_json = serde_json::to_string(&thoughts).map_err(|e| e.to_string())?;
    let tool_calls_json = serde_json::to_string(&tool_calls).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_task_messages (id, task_id, role, content, attachments_json, thoughts_json, tool_calls_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                task_id,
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
    Ok(OrchTaskMessage {
        id,
        task_id: task_id.to_string(),
        role,
        content: content.to_string(),
        attachments,
        thoughts,
        tool_calls,
        created_at: now,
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
                 WHERE working = 1",
                params![now_rfc3339()],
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

const PLAN_SIDE_CHAT_COLS: &str = "id, decision_id, task_id, title, highlight_text, section_heading, status, model_override, draft_spec_markdown, draft_questions_json, edits_json, conflict_note, position, created_at, updated_at";

fn row_to_plan_side_chat(r: &Row<'_>) -> rusqlite::Result<OrchPlanSideChat> {
    let draft_questions_json: Option<String> = r.get(9)?;
    let edits_json: String = r.get(10)?;
    Ok(OrchPlanSideChat {
        id: r.get(0)?,
        decision_id: r.get(1)?,
        task_id: r.get(2)?,
        title: r.get(3)?,
        highlight_text: r.get(4)?,
        section_heading: r.get(5)?,
        status: r.get(6)?,
        model_override: r.get(7)?,
        draft_spec_markdown: r.get(8)?,
        draft_questions: draft_questions_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        edits: serde_json::from_str(&edits_json).unwrap_or_default(),
        conflict_note: r.get(11)?,
        position: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
        messages: Vec::new(),
    })
}

pub struct CreateOrchPlanSideChatParams<'a> {
    pub decision_id: &'a str,
    pub task_id: &'a str,
    pub title: &'a str,
    pub highlight_text: &'a str,
    pub section_heading: Option<&'a str>,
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
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_plan_side_chats (id, decision_id, task_id, title, highlight_text, section_heading, status, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open',
                     (SELECT COALESCE(MAX(position), -1) + 1 FROM orch_plan_side_chats WHERE decision_id = ?2),
                     ?7, ?7)",
            params![id, p.decision_id, p.task_id, title, highlight_text, section_heading, now],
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
            "UPDATE orch_plan_side_chats SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status, now_rfc3339()],
        )
        .map(|affected| affected > 0)
        .map_err(|e| format!("set plan side chat status: {e}"))
    })
}

const ARTIFACT_SIDE_CHAT_COLS: &str = "id, artifact_id, task_id, title, anchor_kind, anchor_json, status, model_override, draft_content, edits_json, conflict_note, sent_to_thread_at, position, created_at, updated_at";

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
        position: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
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
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_side_chats SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status, now_rfc3339()],
        )
        .map(|affected| affected > 0)
        .map_err(|e| format!("set artifact side chat status: {e}"))
    })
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
        created_at: r.get(8)?,
    })
}

#[allow(clippy::too_many_arguments)]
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
        created_at: now,
    })
}

pub fn list_artifact_side_chat_messages(
    db: &Database,
    chat_id: &str,
) -> Result<Vec<OrchArtifactSideChatMessage>, String> {
    db.with_conn(|conn| {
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
    })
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
        created_at: r.get(8)?,
    })
}

#[allow(clippy::too_many_arguments)]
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
        created_at: now,
    })
}

pub fn list_standalone_chat_messages(
    db: &Database,
    chat_id: &str,
) -> Result<Vec<OrchStandaloneChatMessage>, String> {
    db.with_conn(|conn| {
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
    })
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
        created_at: r.get(8)?,
    })
}

#[allow(clippy::too_many_arguments)]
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
        created_at: now,
    })
}

pub fn list_decision_chat_messages(
    db: &Database,
    decision_id: &str,
    question_id: Option<&str>,
) -> Result<Vec<OrchDecisionChatMessage>, String> {
    db.with_conn(|conn| {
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
    })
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

fn normalize_metadata_obj(raw: Option<Value>) -> Value {
    match raw {
        Some(v) if v.is_object() => v,
        _ => json!({}),
    }
}

fn cap_artifact_content(raw: Option<&str>) -> Option<String> {
    raw.map(|c| {
        if c.chars().count() > MAX_ARTIFACT_CONTENT_CHARS {
            c.chars().take(MAX_ARTIFACT_CONTENT_CHARS).collect::<String>()
        } else {
            c.to_string()
        }
    })
    .filter(|s| !s.is_empty())
}

pub fn create_artifact(db: &Database, p: CreateOrchArtifactParams) -> Result<OrchArtifact, String> {
    let kind = coerce_markdown_mermaid_kind(normalize_artifact_kind(&p.kind)?, p.content.as_deref());
    let title = cap_text(&p.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return Err("Artifact title cannot be empty".to_string());
    }
    let path = opt_trimmed(p.path.as_deref());
    let content = cap_artifact_content(p.content.as_deref());
    let metadata = normalize_metadata_obj(p.metadata);
    let metadata_json = serde_json::to_string(&metadata).map_err(|e| e.to_string())?;
    let decision_id = opt_trimmed(p.decision_id.as_deref());
    let id = format!("oart_{}", Uuid::new_v4());
    let rev_id = format!("orev_{}", Uuid::new_v4());
    let now = now_rfc3339();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifacts (id, task_id, decision_id, kind, title, path, content, version, updated_at, edited_by_user, metadata_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, 0, ?9, ?8)",
            params![id, p.task_id, decision_id, kind, title, path, content, now, metadata_json],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, created_at)
             VALUES (?1, ?2, 1, 'agent', ?3, ?4, 'Initial version', ?5)",
            params![rev_id, id, title, content, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    let artifact = OrchArtifact {
        id,
        task_id: p.task_id,
        decision_id,
        kind,
        title,
        path,
        content,
        version: 1,
        updated_at: now.clone(),
        edited_by_user: false,
        metadata,
        created_at: now,
    };
    media_snapshot::capture_or_warn(db, &artifact);
    Ok(artifact)
}

pub fn update_artifact(
    db: &Database,
    id: &str,
    patch: UpdateOrchArtifactParams,
) -> Result<Option<OrchArtifact>, String> {
    let Some(mut art) = get_artifact(db, id)? else {
        return Ok(None);
    };
    let prev_title = art.title.clone();
    let prev_content = art.content.clone();
    let prev_version = art.version.max(1);
    let prev_author = if art.edited_by_user { "user" } else { "agent" };
    let prev_created = art.updated_at.clone();

    if let Some(t) = patch.title {
        let capped = cap_text(&t, MAX_TITLE_CHARS);
        if capped.is_empty() {
            return Err("Artifact title cannot be empty".to_string());
        }
        art.title = capped;
    }
    if let Some(c) = patch.content {
        art.content = if c.chars().count() > MAX_ARTIFACT_CONTENT_CHARS {
            Some(c.chars().take(MAX_ARTIFACT_CONTENT_CHARS).collect::<String>())
        } else {
            Some(c)
        };
    }
    if let Some(meta) = patch.metadata {
        let mut meta = normalize_metadata_obj(Some(meta));
        if !meta["ref"].is_string() && art.metadata["ref"].is_string() {
            meta["ref"] = art.metadata["ref"].clone();
        }
        art.metadata = meta;
    }
    let author = match patch.author.trim().to_ascii_lowercase().as_str() {
        "user" => "user".to_string(),
        _ => "agent".to_string(),
    };
    let next_version = prev_version + 1;
    let now = now_rfc3339();
    art.version = next_version;
    art.updated_at = now.clone();
    art.edited_by_user = author == "user";

    let metadata_json = serde_json::to_string(&art.metadata).map_err(|e| e.to_string())?;
    let summary = opt_trimmed(patch.summary.as_deref()).map(|s| cap_text(&s, 240));
    let rev_id = format!("orev_{}", Uuid::new_v4());
    let backfill_rev_id = format!("orev_{}", Uuid::new_v4());

    db.with_conn(|conn| {
        let existing_rev_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM orch_artifact_revisions WHERE artifact_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if existing_rev_count == 0 {
            conn.execute(
                "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'Initial version', ?7)",
                params![
                    backfill_rev_id,
                    id,
                    prev_version,
                    prev_author,
                    prev_title,
                    prev_content,
                    prev_created
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "UPDATE orch_artifacts
             SET title = ?1, content = ?2, version = ?3, updated_at = ?4, edited_by_user = ?5, metadata_json = ?6
             WHERE id = ?7",
            params![
                art.title,
                art.content,
                art.version,
                art.updated_at,
                if art.edited_by_user { 1i64 } else { 0i64 },
                metadata_json,
                id
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO orch_artifact_revisions (id, artifact_id, version, author, title, content, summary, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                rev_id,
                id,
                art.version,
                author,
                art.title,
                art.content,
                summary,
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    media_snapshot::capture_or_warn(db, &art);
    Ok(Some(art))
}

pub fn list_artifact_revisions(
    db: &Database,
    artifact_id: &str,
) -> Result<Vec<OrchArtifactRevision>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, artifact_id, version, author, title, content, summary, created_at
                 FROM orch_artifact_revisions
                 WHERE artifact_id = ?1
                 ORDER BY version DESC, created_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![artifact_id], row_to_artifact_revision)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}

pub fn restore_artifact_revision(
    db: &Database,
    artifact_id: &str,
    target_version: i64,
) -> Result<Option<OrchArtifact>, String> {
    let target = db.with_conn(|conn| {
        conn.query_row(
            "SELECT id, artifact_id, version, author, title, content, summary, created_at
             FROM orch_artifact_revisions
             WHERE artifact_id = ?1 AND version = ?2
             LIMIT 1",
            params![artifact_id, target_version],
            row_to_artifact_revision,
        )
        .optional()
        .map_err(|e| e.to_string())
    })?;
    let Some(rev) = target else {
        return Ok(None);
    };
    update_artifact(
        db,
        artifact_id,
        UpdateOrchArtifactParams {
            title: Some(rev.title),
            content: Some(rev.content.unwrap_or_default()),
            metadata: None,
            author: "user".to_string(),
            summary: Some(format!("Restored v{target_version}")),
        },
    )
}

pub fn create_artifact_annotation(
    db: &Database,
    p: CreateOrchAnnotationParams,
) -> Result<OrchArtifactAnnotation, String> {
    let kind = normalize_annotation_kind(p.kind.as_deref())?;
    let body = cap_text(&p.body, MAX_ANNOTATION_BODY_CHARS);
    if body.is_empty() && p.attachments.is_empty() {
        return Err("Annotation body cannot be empty".to_string());
    }
    let quote = opt_trimmed(p.quote.as_deref()).map(|s| cap_text(&s, 1_200));
    let heading = opt_trimmed(p.heading.as_deref()).map(|s| cap_text(&s, 200));
    let variant_id = opt_trimmed(p.variant_id.as_deref()).map(|s| cap_text(&s, 120));
    let selector = opt_trimmed(p.selector.as_deref()).map(|s| cap_text(&s, 400));
    let element_label = opt_trimmed(p.element_label.as_deref()).map(|s| cap_text(&s, 200));
    let viewport = opt_trimmed(p.viewport.as_deref()).map(|s| cap_text(&s, 40));
    let x_pct = p.x_pct.map(|v| v.clamp(0.0, 100.0));
    let y_pct = p.y_pct.map(|v| v.clamp(0.0, 100.0));
    let id = format!("oann_{}", Uuid::new_v4());
    let now = now_rfc3339();
    let attachments_json = serde_json::to_string(&p.attachments).map_err(|e| e.to_string())?;

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_artifact_annotations (id, artifact_id, task_id, kind, status, body, quote, heading, line_start, line_end, variant_id, x_pct, y_pct, selector, element_label, viewport, created_at, updated_at, attachments_json)
             VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16, ?17)",
            params![
                id,
                p.artifact_id,
                p.task_id,
                kind,
                body,
                quote,
                heading,
                p.line_start,
                p.line_end,
                variant_id,
                x_pct,
                y_pct,
                selector,
                element_label,
                viewport,
                now,
                attachments_json
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;

    Ok(OrchArtifactAnnotation {
        id,
        artifact_id: p.artifact_id,
        task_id: p.task_id,
        kind,
        status: "open".to_string(),
        body,
        quote,
        heading,
        line_start: p.line_start,
        line_end: p.line_end,
        variant_id,
        x_pct,
        y_pct,
        selector,
        element_label,
        viewport,
        attachments: p.attachments,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub fn get_artifact_annotation(
    db: &Database,
    id: &str,
) -> Result<Option<OrchArtifactAnnotation>, String> {
    db.with_conn(|conn| {
        conn.query_row(
            &format!("SELECT {ANNOTATION_COLS} FROM orch_artifact_annotations WHERE id = ?1"),
            params![id],
            row_to_annotation,
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}

pub fn list_artifact_annotations(
    db: &Database,
    artifact_id: &str,
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ANNOTATION_COLS} FROM orch_artifact_annotations
                 WHERE artifact_id = ?1
                 ORDER BY created_at ASC, rowid ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![artifact_id], row_to_annotation)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    })
}

pub fn list_open_annotations_for_artifacts(
    db: &Database,
    artifact_ids: &[String],
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    if artifact_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for aid in artifact_ids {
        for ann in list_artifact_annotations(db, aid)? {
            if ann.status == "open" {
                out.push(ann);
            }
        }
    }
    Ok(out)
}

pub fn update_artifact_annotation(
    db: &Database,
    id: &str,
    patch: UpdateOrchAnnotationParams,
) -> Result<Option<OrchArtifactAnnotation>, String> {
    let Some(mut ann) = get_artifact_annotation(db, id)? else {
        return Ok(None);
    };
    if let Some(body) = patch.body {
        ann.body = cap_text(&body, MAX_ANNOTATION_BODY_CHARS);
    }
    if let Some(attachments) = patch.attachments {
        ann.attachments = attachments;
    }
    if ann.body.is_empty() && ann.attachments.is_empty() {
        return Err("Annotation body cannot be empty".to_string());
    }
    if let Some(status) = patch.status {
        ann.status = normalize_annotation_status(&status)?;
    }
    ann.updated_at = now_rfc3339();
    let attachments_json = serde_json::to_string(&ann.attachments).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_artifact_annotations SET body = ?1, status = ?2, updated_at = ?3, attachments_json = ?4 WHERE id = ?5",
            params![ann.body, ann.status, ann.updated_at, attachments_json, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    Ok(Some(ann))
}

pub fn delete_artifact_annotation(db: &Database, id: &str) -> Result<bool, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute(
                "DELETE FROM orch_artifact_annotations WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    })
}

pub fn mark_artifact_annotations_sent(
    db: &Database,
    artifact_id: &str,
    ids: Option<&[String]>,
) -> Result<Vec<OrchArtifactAnnotation>, String> {
    let now = now_rfc3339();
    db.with_conn(|conn| {
        match ids {
            Some(list) if !list.is_empty() => {
                for id in list {
                    conn.execute(
                        "UPDATE orch_artifact_annotations SET status = 'sent', updated_at = ?1
                         WHERE id = ?2 AND artifact_id = ?3 AND status = 'open'",
                        params![now, id, artifact_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            _ => {
                conn.execute(
                    "UPDATE orch_artifact_annotations SET status = 'sent', updated_at = ?1
                     WHERE artifact_id = ?2 AND status = 'open'",
                    params![now, artifact_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })?;
    list_artifact_annotations(db, artifact_id)
}

pub fn get_artifact(db: &Database, id: &str) -> Result<Option<OrchArtifact>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts WHERE id = ?1"
            ))
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![id], row_to_artifact)
            .map_err(|e| e.to_string())?;
        match rows.next() {
            Some(row) => row.map(Some).map_err(|e| e.to_string()),
            None => Ok(None),
        }
    })
}

pub fn list_artifacts(db: &Database, task_id: Option<&str>) -> Result<Vec<OrchArtifact>, String> {
    db.with_conn(|conn| {
        let mut stmt = if task_id.is_some() {
            conn.prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts WHERE task_id = ?1 ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        } else {
            conn.prepare(&format!(
                "SELECT {ARTIFACT_COLS} FROM orch_artifacts ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(|e| e.to_string())?
        };
        let rows = if let Some(tid) = task_id {
            stmt.query_map(params![tid], row_to_artifact)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            stmt.query_map([], row_to_artifact)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        Ok(rows)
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

const ROUTING_FEEDBACK_COLS: &str = "id, task_id, task_title, prompt_snippet, project_id, project_name, actual_agent_id, actual_model, actual_tier, actual_task_class, expected_agent_id, expected_model, expected_tier, reason, created_at";

fn row_to_routing_feedback(r: &Row<'_>) -> rusqlite::Result<OrchRoutingFeedback> {
    Ok(OrchRoutingFeedback {
        id: r.get(0)?,
        task_id: r.get(1)?,
        task_title: r.get(2)?,
        prompt_snippet: r.get(3)?,
        project_id: r.get(4)?,
        project_name: r.get(5)?,
        actual_agent_id: r.get(6)?,
        actual_model: r.get(7)?,
        actual_tier: r.get(8)?,
        actual_task_class: r.get(9)?,
        expected_agent_id: r.get(10)?,
        expected_model: r.get(11)?,
        expected_tier: r.get(12)?,
        reason: r.get(13)?,
        created_at: r.get(14)?,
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
    pub actual_tier: Option<String>,
    pub actual_task_class: Option<String>,
    pub expected_agent_id: Option<String>,
    pub expected_model: Option<String>,
    pub expected_tier: Option<String>,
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
    let actual_tier = opt_trimmed(p.actual_tier.as_deref()).map(|s| cap_text(&s, 64));
    let actual_task_class = opt_trimmed(p.actual_task_class.as_deref()).map(|s| cap_text(&s, 64));
    let expected_agent_id = opt_trimmed(p.expected_agent_id.as_deref()).map(|s| cap_text(&s, 64));
    let expected_model = opt_trimmed(p.expected_model.as_deref()).map(|s| cap_text(&s, 160));
    let expected_tier = opt_trimmed(p.expected_tier.as_deref()).map(|s| cap_text(&s, 64));
    let reason = cap_text(&p.reason, 600);
    let id = format!("rfb_{}", Uuid::new_v4());
    let now = now_rfc3339();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO orch_routing_feedback (id, task_id, task_title, prompt_snippet, project_id, project_name, actual_agent_id, actual_model, actual_tier, actual_task_class, expected_agent_id, expected_model, expected_tier, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                id,
                task_id,
                task_title,
                prompt_snippet,
                project_id,
                project_name,
                actual_agent_id,
                actual_model,
                actual_tier,
                actual_task_class,
                expected_agent_id,
                expected_model,
                expected_tier,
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
        actual_tier,
        actual_task_class,
        expected_agent_id,
        expected_model,
        expected_tier,
        reason,
        created_at: now,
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

pub fn clear_routing_feedback(db: &Database) -> Result<usize, String> {
    db.with_conn(|conn| {
        let affected = conn
            .execute("DELETE FROM orch_routing_feedback", [])
            .map_err(|e| e.to_string())?;
        Ok(affected)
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

#[cfg(test)]
mod concurrent_update_tests {
    use super::*;

    #[test]
    fn an_activity_update_does_not_undo_a_status_set_at_the_same_moment() {
        let tmp = std::env::temp_dir().join(format!("roger-store-race-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let id = create_task(
            &db,
            CreateOrchTaskParams {
                title: "Needs approval".into(),
                goal: "Run check".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        let set = |patch| {
            update_task(&db, &id, patch).unwrap().unwrap();
        };
        let status = |status| UpdateOrchTaskParams {
            status: Some(status),
            ..Default::default()
        };

        for round in 0..500 {
            set(status(OrchTaskStatus::Running));
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    start.wait();
                    set(UpdateOrchTaskParams {
                        current_activity: Some(Some("Reading a file".into())),
                        ..Default::default()
                    });
                });
                scope.spawn(|| {
                    start.wait();
                    set(status(OrchTaskStatus::NeedsApproval));
                });
            });
            assert_eq!(
                get_task(&db, &id).unwrap().unwrap().status,
                OrchTaskStatus::NeedsApproval,
                "lost in round {round}"
            );
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
