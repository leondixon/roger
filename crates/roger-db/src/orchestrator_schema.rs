use rusqlite::Connection;

pub fn init_orchestrator_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS orch_tasks (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            goal TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'queued',
            project_id TEXT,
            repo_id TEXT,
            branch TEXT,
            base_branch TEXT,
            worktree_path TEXT,
            agent_id TEXT NOT NULL DEFAULT 'claude',
            model TEXT NOT NULL DEFAULT 'opus-medium',
            task_class TEXT,
            model_tier TEXT,
            work_type TEXT,
            routing_slot TEXT,
            base_routing_slot TEXT,
            slot_escalation_reason TEXT,
            verification_failures_on_slot INTEGER NOT NULL DEFAULT 0,
            is_writer INTEGER NOT NULL DEFAULT 0,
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
            merge_priority INTEGER NOT NULL DEFAULT 0,
            merge_queued_at TEXT,
            merge_in_progress INTEGER NOT NULL DEFAULT 0,
            merged_at TEXT,
            acknowledged_at TEXT,
            merge_push_error TEXT,
            merge_blocker_json TEXT,
            merge_check_json TEXT,
            machine_run_json TEXT,
            conflict_resolution_json TEXT,
            files_changed INTEGER NOT NULL DEFAULT 0,
            pre_merge_status TEXT,
            auto_resumed_at TEXT,
            auto_resume_count INTEGER NOT NULL DEFAULT 0,
            ticket_number INTEGER,
            autonomy_mode TEXT NOT NULL DEFAULT 'off',
            loop_config_json TEXT,
            loop_state_json TEXT,
            steps_json TEXT,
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

        CREATE TABLE IF NOT EXISTS orch_remote_runs (
            task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
            run_id TEXT NOT NULL,
            node_id TEXT NOT NULL,
            base_sha TEXT NOT NULL DEFAULT '',
            state TEXT NOT NULL DEFAULT 'waiting',
            partial_message_ids_json TEXT NOT NULL DEFAULT '[]',
            started_at TEXT NOT NULL,
            session_token_hash TEXT,
            PRIMARY KEY (task_id, run_id)
        );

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
            metadata_json TEXT,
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
            question_id TEXT,
            quotes_json TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'open',
            working INTEGER NOT NULL DEFAULT 0,
            error TEXT,
            settled INTEGER NOT NULL DEFAULT 0,
            applied_live INTEGER NOT NULL DEFAULT 0,
            base_spec_snapshot TEXT,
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
            side_chat_id TEXT,
            patch_json TEXT,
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
            resolved_at TEXT,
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

        CREATE TABLE IF NOT EXISTS orch_thread_proposals (
            id TEXT PRIMARY KEY,
            chat_kind TEXT NOT NULL,
            chat_id TEXT NOT NULL,
            message_id TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'new_thread',
            title TEXT NOT NULL,
            prompt TEXT NOT NULL,
            project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
            work_type TEXT NOT NULL DEFAULT 'bounded_feature',
            work_key TEXT,
            requested_node_id TEXT,
            target_task_id TEXT REFERENCES orch_tasks(id) ON DELETE SET NULL,
            delivery_outcome TEXT,
            blocked_by_json TEXT,
            status TEXT NOT NULL DEFAULT 'pending',
            spawned_task_id TEXT REFERENCES orch_tasks(id) ON DELETE SET NULL,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_orch_thread_proposals_chat
            ON orch_thread_proposals(chat_kind, chat_id, position);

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
            actual_slot TEXT,
            actual_work_type TEXT,
            expected_agent_id TEXT,
            expected_model TEXT,
            expected_tier TEXT,
            expected_slot TEXT,
            expected_work_type TEXT,
            reason TEXT NOT NULL DEFAULT '',
            index_decision_id TEXT,
            index_outcome TEXT,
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

        CREATE TABLE IF NOT EXISTS repo_base_health (
            repo_key TEXT NOT NULL,
            base_branch TEXT NOT NULL,
            base_sha TEXT NOT NULL,
            crate_name TEXT NOT NULL,
            status TEXT NOT NULL,
            failed_tests_json TEXT NOT NULL DEFAULT '[]',
            fix_task_id TEXT,
            checked_at TEXT NOT NULL,
            PRIMARY KEY (repo_key, base_branch, base_sha, crate_name)
        );

        CREATE INDEX IF NOT EXISTS idx_repo_base_health_lookup
            ON repo_base_health(repo_key, base_branch, base_sha);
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
    if !task_cols.iter().any(|c| c == "repo_id") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN repo_id TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.repo_id: {e}"))?;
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
    if !task_cols.iter().any(|c| c == "merge_priority") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN merge_priority INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.merge_priority: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "merge_queued_at") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN merge_queued_at TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.merge_queued_at: {e}"))?;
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
    if !task_cols.iter().any(|c| c == "merge_check_json") {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN merge_check_json TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.merge_check_json: {e}"))?;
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
    for column in [
        "work_type",
        "routing_slot",
        "base_routing_slot",
        "slot_escalation_reason",
    ] {
        if !task_cols.iter().any(|c| c == column) {
            conn.execute(&format!("ALTER TABLE orch_tasks ADD COLUMN {column} TEXT"), [])
                .map_err(|e| format!("migrate orch_tasks.{column}: {e}"))?;
        }
    }
    if !task_cols.iter().any(|c| c == "verification_failures_on_slot") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN verification_failures_on_slot INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.verification_failures_on_slot: {e}"))?;
    }
    if !task_cols.iter().any(|c| c == "is_writer") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN is_writer INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.is_writer: {e}"))?;
    }
    let mut fb_stmt = conn
        .prepare("PRAGMA table_info(orch_routing_feedback)")
        .map_err(|e| format!("inspect orch_routing_feedback: {e}"))?;
    let fb_cols: Vec<String> = fb_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_routing_feedback columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_routing_feedback columns: {e}"))?;
    for column in [
        "actual_slot",
        "actual_work_type",
        "expected_slot",
        "expected_work_type",
        "index_decision_id",
        "index_outcome",
    ] {
        if !fb_cols.iter().any(|c| c == column) {
            conn.execute(
                &format!("ALTER TABLE orch_routing_feedback ADD COLUMN {column} TEXT"),
                [],
            )
            .map_err(|e| format!("migrate orch_routing_feedback.{column}: {e}"))?;
        }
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

    crate::Database::ensure_columns(conn, "orch_remote_runs", &[("session_token_hash", "TEXT")])?;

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
        "machine_run_json",
        "steps_json",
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
    if !task_cols.iter().any(|c| c == "vault_secret_keys_json") {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN vault_secret_keys_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.vault_secret_keys_json: {e}"))?;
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
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS orch_task_waits (
            task_id TEXT NOT NULL,
            waits_for_id TEXT NOT NULL,
            waits_for_title TEXT NOT NULL,
            rule TEXT NOT NULL,
            held INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            released_at TEXT,
            outcome TEXT,
            require_merge INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (task_id, waits_for_id)
        );
        CREATE INDEX IF NOT EXISTS idx_orch_task_waits_for
            ON orch_task_waits(waits_for_id);",
    )
    .map_err(|e| format!("create orch_task_waits: {e}"))?;
    let has_require_merge: bool = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('orch_task_waits') WHERE name='require_merge'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("inspect orch_task_waits.require_merge: {e}"))?;
    if !has_require_merge {
        conn.execute(
            "ALTER TABLE orch_task_waits ADD COLUMN require_merge INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("migrate orch_task_waits.require_merge: {e}"))?;
    }
    let has_clank_mode: bool = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('orch_tasks') WHERE name='clank_mode'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("inspect orch_tasks.clank_mode: {e}"))?;
    if !has_clank_mode {
        conn.execute(
            "ALTER TABLE orch_tasks ADD COLUMN clank_mode TEXT NOT NULL DEFAULT 'auto' CHECK (clank_mode IN ('auto', 'on', 'off'))",
            [],
        )
        .map_err(|e| format!("migrate orch_tasks.clank_mode: {e}"))?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS orch_clank_slices (
            lead_task_id TEXT NOT NULL,
            key TEXT NOT NULL,
            position INTEGER NOT NULL,
            title TEXT NOT NULL,
            prompt TEXT NOT NULL,
            work_type TEXT NOT NULL,
            owns_json TEXT NOT NULL,
            depends_on_json TEXT NOT NULL DEFAULT '[]',
            checks_json TEXT NOT NULL DEFAULT '[]',
            state TEXT NOT NULL CHECK (state IN ('waiting', 'running', 'merging', 'merged', 'handed_back', 'cancelled')),
            attempt INTEGER NOT NULL DEFAULT 0,
            slot TEXT NOT NULL,
            task_id TEXT,
            last_error TEXT,
            stray_files_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (lead_task_id, key)
        );
        CREATE INDEX IF NOT EXISTS idx_orch_clank_slices_task
            ON orch_clank_slices(task_id);",
    )
    .map_err(|e| format!("create orch_clank_slices: {e}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_machines(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, home_machine_id TEXT);",
    )
    .map_err(|e| format!("init sync_machines: {e}"))?;
    let has_home: bool = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('orch_tasks') WHERE name='home_machine_id'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("inspect orch_tasks.home_machine_id: {e}"))?;
    if !has_home {
        conn.execute("ALTER TABLE orch_tasks ADD COLUMN home_machine_id TEXT", [])
            .map_err(|e| format!("migrate orch_tasks.home_machine_id: {e}"))?;
    }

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
    if !dec_cols.iter().any(|c| c == "metadata_json") {
        conn.execute(
            "ALTER TABLE orch_decisions ADD COLUMN metadata_json TEXT",
            [],
        )
        .map_err(|e| format!("migrate orch_decisions.metadata_json: {e}"))?;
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

    let mut side_stmt = conn
        .prepare("PRAGMA table_info(orch_plan_side_chats)")
        .map_err(|e| format!("inspect orch_plan_side_chats: {e}"))?;
    let side_cols: Vec<String> = side_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_plan_side_chats columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_plan_side_chats columns: {e}"))?;
    for (col, sql) in [
        (
            "question_id",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN question_id TEXT",
        ),
        (
            "quotes_json",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN quotes_json TEXT NOT NULL DEFAULT '[]'",
        ),
        (
            "working",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN working INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "error",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN error TEXT",
        ),
        (
            "settled",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN settled INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "applied_live",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN applied_live INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "base_spec_snapshot",
            "ALTER TABLE orch_plan_side_chats ADD COLUMN base_spec_snapshot TEXT",
        ),
    ] {
        if !side_cols.iter().any(|c| c == col) {
            conn.execute(sql, [])
                .map_err(|e| format!("migrate orch_plan_side_chats.{col}: {e}"))?;
        }
    }

    let mut prop_stmt = conn
        .prepare("PRAGMA table_info(orch_thread_proposals)")
        .map_err(|e| format!("inspect orch_thread_proposals: {e}"))?;
    let prop_cols: Vec<String> = prop_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_thread_proposals columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_thread_proposals columns: {e}"))?;
    for (col, sql) in [
        (
            "kind",
            "ALTER TABLE orch_thread_proposals ADD COLUMN kind TEXT NOT NULL DEFAULT 'new_thread'",
        ),
        (
            "target_task_id",
            "ALTER TABLE orch_thread_proposals ADD COLUMN target_task_id TEXT REFERENCES orch_tasks(id) ON DELETE SET NULL",
        ),
        (
            "delivery_outcome",
            "ALTER TABLE orch_thread_proposals ADD COLUMN delivery_outcome TEXT",
        ),
        (
            "requested_node_id",
            "ALTER TABLE orch_thread_proposals ADD COLUMN requested_node_id TEXT",
        ),
        (
            "blocked_by_json",
            "ALTER TABLE orch_thread_proposals ADD COLUMN blocked_by_json TEXT",
        ),
    ] {
        if !prop_cols.iter().any(|c| c == col) {
            conn.execute(sql, [])
                .map_err(|e| format!("migrate orch_thread_proposals.{col}: {e}"))?;
        }
    }

    let mut rev_stmt = conn
        .prepare("PRAGMA table_info(orch_artifact_revisions)")
        .map_err(|e| format!("inspect orch_artifact_revisions: {e}"))?;
    let rev_cols: Vec<String> = rev_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_artifact_revisions columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_artifact_revisions columns: {e}"))?;
    for (col, sql) in [
        (
            "side_chat_id",
            "ALTER TABLE orch_artifact_revisions ADD COLUMN side_chat_id TEXT",
        ),
        (
            "patch_json",
            "ALTER TABLE orch_artifact_revisions ADD COLUMN patch_json TEXT",
        ),
    ] {
        if !rev_cols.iter().any(|c| c == col) {
            conn.execute(sql, [])
                .map_err(|e| format!("migrate orch_artifact_revisions.{col}: {e}"))?;
        }
    }

    let mut art_sc_stmt = conn
        .prepare("PRAGMA table_info(orch_artifact_side_chats)")
        .map_err(|e| format!("inspect orch_artifact_side_chats: {e}"))?;
    let art_sc_cols: Vec<String> = art_sc_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("query orch_artifact_side_chats columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read orch_artifact_side_chats columns: {e}"))?;
    if !art_sc_cols.iter().any(|c| c == "resolved_at") {
        conn.execute(
            "ALTER TABLE orch_artifact_side_chats ADD COLUMN resolved_at TEXT",
            [],
        )
        .map_err(|e| format!("migrate orch_artifact_side_chats.resolved_at: {e}"))?;
    }
    Ok(())
}

