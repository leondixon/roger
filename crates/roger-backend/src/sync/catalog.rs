use roger_sync::{Catalog, Home, Table};
use rusqlite::{Connection, OptionalExtension};

const fn child(
    name: &'static str,
    key: &'static [&'static str],
    table: &'static str,
    column: &'static str,
) -> Table {
    Table {
        name,
        key,
        home: Home::Parent { table, column },
        local: &[],
    }
}

const fn homed(name: &'static str, local: &'static [(&'static str, &'static str)]) -> Table {
    Table {
        name,
        key: &["id"],
        home: Home::Column("home_machine_id"),
        local,
    }
}

const ID: &[&str] = &["id"];

/// why: settings, keys, agent sessions, workers and caches belong to one machine and stay there.
pub const CATALOG: Catalog = Catalog {
    tables: &[
        homed("sync_machines", &[]),
        Table {
            name: "projects",
            key: ID,
            home: Home::Shared,
            local: &[("path", "''"), ("default_node_id", "NULL")],
        },
        Table {
            name: "workspace_repos",
            key: &["project_id", "repo_id"],
            home: Home::Shared,
            local: &[("path", "''")],
        },
        homed("orch_tasks", &[]),
        child("orch_task_messages", ID, "orch_tasks", "task_id"),
        child("orch_queued_messages", ID, "orch_tasks", "task_id"),
        child(
            "orch_task_waits",
            &["task_id", "waits_for_id"],
            "orch_tasks",
            "task_id",
        ),
        child("orch_decisions", ID, "orch_tasks", "task_id"),
        child(
            "orch_decision_chat_messages",
            ID,
            "orch_decisions",
            "decision_id",
        ),
        child("orch_plan_replies", ID, "orch_decisions", "decision_id"),
        child("orch_plan_side_chats", ID, "orch_decisions", "decision_id"),
        child("orch_artifacts", ID, "orch_tasks", "task_id"),
        child(
            "orch_artifact_revisions",
            ID,
            "orch_artifacts",
            "artifact_id",
        ),
        child(
            "orch_artifact_annotations",
            ID,
            "orch_artifacts",
            "artifact_id",
        ),
        child(
            "orch_artifact_side_chats",
            ID,
            "orch_artifacts",
            "artifact_id",
        ),
        child(
            "orch_artifact_side_chat_messages",
            ID,
            "orch_artifact_side_chats",
            "chat_id",
        ),
        homed("sync_requests", &[("shown_json", "NULL")]),
        homed("sync_request_results", &[]),
        child(
            "sync_clashes",
            &["decision_id"],
            "orch_decisions",
            "decision_id",
        ),
    ],
};

/// why: made when syncing is first turned on, so a Roger that never syncs keeps none of this.
pub fn init_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_requests(
            id TEXT PRIMARY KEY, home_machine_id TEXT, task_id TEXT NOT NULL,
            method TEXT NOT NULL, path TEXT NOT NULL, body_json TEXT NOT NULL,
            seen_json TEXT NOT NULL DEFAULT 'null', shown_json TEXT, created_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_request_results(
            id TEXT PRIMARY KEY, home_machine_id TEXT, task_id TEXT NOT NULL,
            state TEXT NOT NULL, status INTEGER, body_json TEXT, finished_at TEXT NOT NULL,
            told INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS sync_clashes(
            decision_id TEXT PRIMARY KEY REFERENCES orch_decisions(id) ON DELETE CASCADE,
            request_json TEXT NOT NULL, kind TEXT NOT NULL,
            theirs TEXT NOT NULL DEFAULT '', mine TEXT NOT NULL DEFAULT '',
            combined TEXT, chosen TEXT, created_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_adopted(
            project_id TEXT PRIMARY KEY, path TEXT NOT NULL, default_node_id TEXT);
         CREATE TABLE IF NOT EXISTS sync_adopted_repos(
            project_id TEXT NOT NULL, repo_id TEXT NOT NULL, path TEXT NOT NULL,
            PRIMARY KEY (project_id, repo_id));",
    )
    .map_err(|e| format!("init sync tables: {e}"))?;
    Ok(())
}

/// why: a synced number can be higher than any given out here, and numbers must not repeat.
pub fn raise_ticket_counter(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "UPDATE orch_ticket_counter
         SET last = max(last, (SELECT COALESCE(max(ticket_number), 0) FROM orch_tasks))",
        [],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    Task,
    Decision,
    Artifact,
    Annotation,
    PlanReply,
}

impl Subject {
    pub fn table(self) -> &'static str {
        match self {
            Self::Task => "orch_tasks",
            Self::Decision => "orch_decisions",
            Self::Artifact => "orch_artifacts",
            Self::Annotation => "orch_artifact_annotations",
            Self::PlanReply => "orch_plan_replies",
        }
    }

    pub fn task_id(self, conn: &Connection, id: &str) -> Result<Option<String>, String> {
        if self == Self::Task {
            return Ok(Some(id.to_string()));
        }
        conn.query_row(
            &format!("SELECT task_id FROM {} WHERE id = ?1", self.table()),
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }
}
