use rusqlite::Connection;

pub fn init_work_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS work_items (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'in_flight',
            project_id TEXT,
            branch TEXT,
            chat_id TEXT,
            swarm_id TEXT,
            linear_keys_json TEXT NOT NULL DEFAULT '[]',
            areas_json TEXT NOT NULL DEFAULT '[]',
            owner TEXT NOT NULL DEFAULT 'user',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS work_notes (
            id TEXT PRIMARY KEY,
            work_item_id TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT 'user',
            text TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY (work_item_id) REFERENCES work_items(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS work_tasks (
            id TEXT PRIMARY KEY,
            work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL DEFAULT 1,
            title TEXT NOT NULL,
            instructions TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'queued',
            requires_decision INTEGER NOT NULL DEFAULT 0,
            depends_on_task_id TEXT,
            summary TEXT NOT NULL DEFAULT '',
            decision_prompt TEXT,
            decision_answer TEXT,
            artifacts_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_chat_id
            ON work_items(chat_id) WHERE chat_id IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_swarm_id
            ON work_items(swarm_id) WHERE swarm_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_work_items_status_updated
            ON work_items(status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_work_notes_item_created
            ON work_notes(work_item_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_work_tasks_item_seq
            ON work_tasks(work_item_id, seq);
        CREATE INDEX IF NOT EXISTS idx_work_tasks_status_updated
            ON work_tasks(status, updated_at);
        ",
    )
    .map_err(|e| format!("init work tables: {e}"))
}
