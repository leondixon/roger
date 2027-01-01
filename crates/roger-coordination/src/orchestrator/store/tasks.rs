use super::artifacts::list_artifacts;
use super::super::home::HERE;
use super::{now_rfc3339, opt_trimmed, to_optional_json, MAX_SUMMARY_CHARS, MAX_TITLE_CHARS};
use super::super::media_snapshot;
use super::super::types::{
    cap_text, AutonomyMode, ClankMode, ConflictResolution, MergeCheck, ModelSource, OrchLoopConfig,
    OrchLoopState, OrchSuggestedAction, OrchTask, OrchTaskStatus, OrchTaskStep, RoutingSlot,
    SafeguardBlockInfo,
};
use super::super::waits::{finished_outcome_sql, settled_outcome_sql};
use crate::work::extract_linear_keys;
use crate::db::Database;
use crate::models::Attachment;
use crate::workspace::git_diff::MergeBlockerInfo;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_GOAL_CHARS: usize = 24_000;


const MAX_ACTIVITY_CHARS: usize = 500;


#[derive(Debug, Clone, Default)]
pub struct CreateOrchTaskParams {
    pub title: String,
    pub goal: String,
    pub project_id: Option<String>,
    pub repo_id: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub agent_id: String,
    pub model: String,
    pub model_source: Option<ModelSource>,
    pub work_type: Option<String>,
    pub routing_slot: Option<RoutingSlot>,
    pub base_routing_slot: Option<RoutingSlot>,
    pub slot_escalation_reason: Option<String>,
    pub is_writer: bool,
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
    pub model_source: Option<Option<ModelSource>>,
    pub preferred_agent_id: Option<Option<String>>,
    pub preferred_model: Option<Option<String>>,
    pub work_type: Option<Option<String>>,
    pub routing_slot: Option<Option<RoutingSlot>>,
    pub base_routing_slot: Option<Option<RoutingSlot>>,
    pub slot_escalation_reason: Option<Option<String>>,
    pub verification_failures_on_slot: Option<u32>,
    pub is_writer: Option<bool>,
    pub latest_summary: Option<String>,
    /// Outer Option = whether to update; inner Option = Some(text) or None to clear.
    pub current_activity: Option<Option<String>>,
    /// Outer Option = whether to update; inner Option = Some(err) or None to clear.
    pub error: Option<Option<String>>,
    pub safeguard_block: Option<Option<SafeguardBlockInfo>>,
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
    pub merge_check: Option<Option<MergeCheck>>,
    pub conflict_resolution: Option<Option<ConflictResolution>>,
    pub compute_paused_at: Option<Option<String>>,
    pub autonomy_mode: Option<AutonomyMode>,
    pub clank_mode: Option<ClankMode>,
    pub loop_config: Option<Option<OrchLoopConfig>>,
    pub loop_state: Option<Option<OrchLoopState>>,
    pub node_id: Option<Option<String>>,
    pub requested_node_id: Option<Option<String>>,
    pub remote_branch_sha: Option<Option<String>>,
    pub vault_secret_keys: Option<Vec<String>>,
    pub machine_run: Option<Option<roger_protocol::MachineRun>>,
    pub preserve_updated_at: bool,
}


/// why: for `changed_code`, agents that edit through the shell or a subagent never set `files_changed`, so an
/// approved plan or a build class counts too.
const TASK_COLS: &str = concat!("id, title, goal, status, project_id, branch, base_branch, worktree_path, agent_id, model, work_type, routing_slot, latest_summary, current_activity, error, suggested_actions_json, merge_queued, merge_queued_strategy, merge_in_progress, merged_at, acknowledged_at, merge_push_error, created_at, updated_at, work_key, auto_resumed_at, auto_resume_count, merge_blocker_json, conflict_resolution_json,
    COALESCE(
        (SELECT CASE
                    WHEN d.status = 'pending' OR (d.status = 'resolved' AND d.outcome = 'revise') THEN 'planning'
                    WHEN d.status = 'resolved' AND d.outcome = 'approve' THEN 'building'
                END
         FROM orch_decisions d
         WHERE d.task_id = orch_tasks.id AND d.kind = 'plan'
         ORDER BY d.created_at DESC, d.rowid DESC LIMIT 1),
        CASE
            WHEN lower(COALESCE(work_type, '')) IN ('lookup', 'ops_status', 'log_triage', 'codebase_research', 'standard_review', 'high_risk_review', 'arch_visual')
                THEN CASE WHEN files_changed THEN 'building' ELSE 'research' END
            WHEN lower(COALESCE(work_type, '')) IN ('feature_spec', 'swarm_plan', 'ui_ux_design', 'domain_modeling', 'plan_redteam', 'repo_rearchitecture', 'core_engine_design', 'schema_or_contract_overhaul', 'greenfield_system', 'coordination_protocol', '3d_design') THEN 'planning'
            ELSE 'building'
        END
    ),
    (SELECT json_group_array(json_object(
                'task_id', w.waits_for_id, 'title', w.waits_for_title,
                'kind', CASE WHEN w.rule = 'linear_settled' THEN 'linear' ELSE 'thread' END,
                'outcome', w.outcome,
                'created_at', w.created_at, 'resolved_at', w.released_at,
                'require_merge', json(CASE WHEN w.require_merge THEN 'true' ELSE 'false' END),
                'ended', CASE WHEN w.require_merge AND w.released_at IS NULL THEN
                    (SELECT ", settled_outcome_sql!(), "
                     FROM (SELECT w.waits_for_id AS id) x LEFT JOIN orch_tasks t ON t.id = x.id)
                    END))
     FROM (SELECT * FROM orch_task_waits
           WHERE task_id = orch_tasks.id AND rule IN ('settled', 'linear_settled')
           ORDER BY created_at, rowid) w),
    block_note,
    (files_changed
        OR is_writer != 0
        OR lower(COALESCE(work_type, '')) IN ('mechanical_edit', 'small_fix', 'bounded_feature', 'contained_bug', 'tests_and_qa', 'local_refactor', 'build_lint_chore', 'ui_tweak', 'api_or_tool_wiring', 'script_or_fixture', 'skill_or_prompt_edit', 'stateful_bug', 'module_refactor', 'perf_optimization', 'shader_or_graphics', 'security_or_auth', 'cross_repo_migration', 'deep_root_cause', 'breaking_data_migration', '3d_build')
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
    CASE
        WHEN lower(COALESCE(node_id, '')) NOT IN ('', 'local', 'hub')
            THEN (SELECT w.name FROM worker_nodes w WHERE w.id = orch_tasks.node_id)
        WHEN COALESCE(node_id, '') = '' AND status != 'running'
             AND lower(COALESCE(requested_node_id, '')) NOT IN ('', 'auto', 'every', 'local', 'hub')
            THEN (SELECT w.name FROM worker_nodes w WHERE w.id = orch_tasks.requested_node_id)
        ELSE (SELECT m.name FROM sync_machines m WHERE m.id = orch_tasks.home_machine_id)
    END,
    source_task_ids_json,
    base_routing_slot,
    slot_escalation_reason,
    verification_failures_on_slot,
    is_writer,
    (SELECT json_object(
                'task_id', w.waits_for_id,
                'state', CASE WHEN w.outcome = 'merged_pending_reload' THEN 'pending_reload' ELSE 'active' END)
     FROM orch_task_waits w
     WHERE w.task_id = orch_tasks.id
       AND w.rule = 'autofix_merged'
       AND (w.released_at IS NULL OR w.outcome = 'merged_pending_reload')
     ORDER BY w.created_at DESC, w.rowid DESC
     LIMIT 1),
    repo_id,
    vault_secret_keys_json,
    merge_check_json,
    machine_run_json,
    steps_json,
    clank_mode,
    (SELECT json_object(
                'total', COUNT(*),
                'waiting', SUM(c.state = 'waiting'),
                'running', SUM(c.state IN ('running', 'merging') AND c.attempt = 0),
                'retrying', SUM(c.state IN ('running', 'merging') AND c.attempt > 0),
                'merged', SUM(c.state = 'merged'),
                'handed_back', SUM(c.state = 'handed_back'))
     FROM orch_clank_slices c WHERE c.lead_task_id = orch_tasks.id HAVING COUNT(*) > 0),
    model_source,
    safeguard_block_json");


/// An item stays held until its thread is merged, accepted, cancelled, or deleted.
const ACTIVE_ASSIGNMENT: &str = "work_key IS NOT NULL AND status != 'cancelled' AND merged_at IS NULL AND acknowledged_at IS NULL";


fn row_to_task(r: &Row<'_>) -> rusqlite::Result<OrchTask> {
    let status_str: String = r.get(3)?;
    let status = OrchTaskStatus::parse(&status_str).unwrap_or(OrchTaskStatus::Queued);
    let suggested_actions_json: String = r.get(15)?;
    let merge_queued_int: i64 = r.get(16)?;
    let merge_in_progress_int: i64 = r.get(18)?;
    let merge_blocker_json: Option<String> = r.get(27)?;
    let merge_check_json: Option<String> = r.get(58)?;
    let machine_run_json: Option<String> = r.get(59)?;
    let steps_json: Option<String> = r.get(60)?;
    let conflict_resolution_json: Option<String> = r.get(28)?;
    let blocked_by_json: String = r.get(30)?;
    let queued_messages_json: String = r.get(38)?;
    let run_targets_json: String = r.get::<_, Option<String>>(43)?.unwrap_or_default();
    let loop_config_json: Option<String> = r.get(44)?;
    let loop_state_json: Option<String> = r.get(45)?;
    let source_task_ids_json: String = r.get::<_, Option<String>>(50)?.unwrap_or_default();
    let routing_slot_raw: Option<String> = r.get(11)?;
    let base_routing_slot_raw: Option<String> = r.get(51)?;
    let slot_escalation_reason: Option<String> = r.get(52)?;
    let verification_failures_on_slot: u32 = r.get::<_, Option<i64>>(53)?.unwrap_or(0).max(0) as u32;
    let is_writer_int: i64 = r.get::<_, Option<i64>>(54)?.unwrap_or(0);
    let autofix_link_json: Option<String> = r.get(55)?;
    let vault_secret_keys_json: String = r.get::<_, Option<String>>(57)?.unwrap_or_default();
    let clank_mode_raw: Option<String> = r.get(61)?;
    let clank_json: Option<String> = r.get(62)?;
    let model_source_raw: Option<String> = r.get(63)?;
    let safeguard_block_json: Option<String> = r.get(64)?;
    Ok(OrchTask {
        id: r.get(0)?,
        title: r.get(1)?,
        goal: r.get(2)?,
        status,
        project_id: r.get(4)?,
        repo_id: r.get(56)?,
        branch: r.get(5)?,
        base_branch: r.get(6)?,
        worktree_path: r.get(7)?,
        agent_id: r.get(8)?,
        model: r.get(9)?,
        model_source: model_source_raw.as_deref().and_then(ModelSource::parse),
        work_type: r.get(10)?,
        routing_slot: routing_slot_raw.as_deref().and_then(RoutingSlot::parse),
        base_routing_slot: base_routing_slot_raw.as_deref().and_then(RoutingSlot::parse),
        slot_escalation_reason,
        verification_failures_on_slot,
        is_writer: is_writer_int != 0,
        latest_summary: r.get(12)?,
        current_activity: r.get(13)?,
        error: r.get(14)?,
        safeguard_block: safeguard_block_json.and_then(|raw| serde_json::from_str(&raw).ok()),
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
        merge_check: merge_check_json.and_then(|raw| serde_json::from_str(&raw).ok()),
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
        autofix_link: autofix_link_json.and_then(|raw| serde_json::from_str(&raw).ok()),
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
        clank_mode: clank_mode_raw
            .and_then(|raw| ClankMode::parse_strict(&raw).ok())
            .unwrap_or_default(),
        clank: clank_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        loop_config: loop_config_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        loop_state: loop_state_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        node_id: r.get(46)?,
        requested_node_id: r.get(47)?,
        remote_branch_sha: r.get(48)?,
        node_name: r.get(49)?,
        vault_secret_keys: serde_json::from_str(&vault_secret_keys_json).unwrap_or_default(),
        machine_run: machine_run_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        steps: steps_json
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
    })
}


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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldTurn>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct HeldTurn {
    pub keeps_resolution: bool,
    pub pinned: bool,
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


pub fn list_waiting_in_line_ids(db: &Database) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!("SELECT id FROM orch_tasks WHERE status = 'queued' AND (queued_start IS NOT NULL OR (held_prompt IS NOT NULL AND queue_reason IS NOT NULL)) AND {HERE}"))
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
                &format!("SELECT node_id, COUNT(*) FROM orch_tasks
                 WHERE node_id IS NOT NULL AND node_id != '' AND status IN (?1, ?2) AND {HERE}
                 GROUP BY node_id"),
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

pub fn unfinished_by_node(db: &Database) -> Result<HashMap<String, u32>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT node_id, COUNT(*) FROM orch_tasks
                 WHERE node_id IS NOT NULL AND node_id != ''
                   AND status NOT IN (?1, ?2, ?3)
                   AND {HERE}
                 GROUP BY node_id"
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![
                    OrchTaskStatus::Completed.as_str(),
                    OrchTaskStatus::Failed.as_str(),
                    OrchTaskStatus::Cancelled.as_str()
                ],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.max(0) as u32)),
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    })
}

pub fn unfinished_on_node(db: &Database, node_id: &str) -> Result<u32, String> {
    let trimmed = node_id.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    db.with_conn(|conn| {
        let count: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM orch_tasks
                     WHERE node_id = ?1
                       AND status NOT IN (?2, ?3, ?4)
                       AND {HERE}"
                ),
                params![
                    trimmed,
                    OrchTaskStatus::Completed.as_str(),
                    OrchTaskStatus::Failed.as_str(),
                    OrchTaskStatus::Cancelled.as_str()
                ],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(count.max(0) as u32)
    })
}


pub fn list_compute_queued_tasks(db: &Database) -> Result<Vec<OrchTask>, String> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM orch_tasks WHERE status = 'queued' AND queue_reason IS NOT NULL AND {HERE} ORDER BY CASE WHEN compute_paused_at IS NOT NULL THEN 0 ELSE 1 END ASC, compute_paused_at ASC, created_at ASC, rowid ASC"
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
                &format!("SELECT COUNT(*) FROM orch_tasks WHERE status = 'queued' AND queue_reason IS NOT NULL AND {HERE}"),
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
                &format!("SELECT COUNT(*) FROM orch_tasks WHERE status = 'queued' AND compute_paused_at IS NOT NULL AND {HERE}"),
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
        for (id, prefix) in rows.flatten() {
            let normalized = crate::ticket_prefix::normalize_ticket_prefix(&prefix);
            if !normalized.is_empty() {
                map.insert(id, normalized);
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
    let repo_id = opt_trimmed(p.repo_id.as_deref());
    let branch = opt_trimmed(p.branch.as_deref());
    let base_branch = opt_trimmed(p.base_branch.as_deref());
    let worktree_path = opt_trimmed(p.worktree_path.as_deref());
    let work_type = opt_trimmed(p.work_type.as_deref()).map(|s| cap_text(&s, 64));
    let routing_slot = p.routing_slot;
    let base_routing_slot = p.base_routing_slot;
    let slot_escalation_reason =
        opt_trimmed(p.slot_escalation_reason.as_deref()).map(|s| cap_text(&s, 64));
    let is_writer = p.is_writer;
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
        super::super::fallback::primary_for_new_thread(db, &agent_id, &model, routing_slot);
    let (preferred_agent_id, preferred_model) = primary.map(|c| (c.agent, c.model)).unzip();

    db.with_conn(|conn| {
        if !p.allow_duplicate_work_key {
            if let Some(ref key) = work_key {
                ensure_work_key_free(conn, key, None)?;
            }
        }
        conn.execute(
            "INSERT INTO orch_tasks (id, title, goal, status, project_id, repo_id, branch, base_branch, worktree_path, agent_id, model, model_source, work_type, routing_slot, base_routing_slot, slot_escalation_reason, verification_failures_on_slot, is_writer, latest_summary, current_activity, error, suggested_actions_json, created_at, updated_at, work_key, parent_task_id, preferred_agent_id, preferred_model, requested_node_id, source_task_ids_json, vault_secret_keys_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?23, ?6, ?7, ?8, ?9, ?10, ?24, ?11, ?12, ?13, ?14, 0, ?15, '', NULL, NULL, '[]', ?16, ?16, ?17, ?18, ?19, ?20, ?21, ?22, '[]')",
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
                work_type,
                routing_slot.map(|s| s.as_str()),
                base_routing_slot.map(|s| s.as_str()),
                slot_escalation_reason,
                if is_writer { 1i64 } else { 0i64 },
                now,
                work_key,
                parent_task_id,
                preferred_agent_id,
                preferred_model,
                requested_node_id,
                source_task_ids_json,
                repo_id,
                p.model_source.map(ModelSource::as_str)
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


pub fn list_open_machine_runs(db: &Database) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        conn.prepare(&format!(
            "SELECT id FROM orch_tasks
             WHERE machine_run_json IS NOT NULL AND acknowledged_at IS NULL
               AND status != 'cancelled' AND {HERE}"
        ))
        .and_then(|mut stmt| stmt.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())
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


/// why: anything that acts on threads by itself must leave the ones that run on another Mac alone.
pub fn list_tasks_here(db: &Database) -> Result<Vec<OrchTask>, String> {
    let away: std::collections::HashSet<String> = db.with_conn(|conn| {
        conn.prepare(&format!("SELECT id FROM orch_tasks WHERE NOT ({HERE})"))
            .and_then(|mut stmt| stmt.query_map([], |r| r.get(0))?.collect())
            .map_err(|e| e.to_string())
    })?;
    let mut tasks = list_tasks(db, None, None, None)?;
    tasks.retain(|task| !away.contains(&task.id));
    Ok(tasks)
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


#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionError {
    NotFound,
    Conflict {
        current: OrchTaskStatus,
        attempted: OrchTaskStatus,
    },
    Db(String),
}

impl std::fmt::Display for TransitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "task not found"),
            Self::Conflict { current, attempted } => write!(
                f,
                "cannot transition task from {} to {}",
                current.as_str(),
                attempted.as_str()
            ),
            Self::Db(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for TransitionError {}

pub fn transition_task(
    db: &Database,
    id: &str,
    expected_from: &[OrchTaskStatus],
    next_status: OrchTaskStatus,
    mut patch: UpdateOrchTaskParams,
) -> Result<OrchTask, TransitionError> {
    db.with_conn(|conn| {
        let Some(current) = task_row(conn, id)? else {
            return Ok(Err(TransitionError::NotFound));
        };
        if !expected_from.is_empty() && !expected_from.contains(&current.status) {
            return Ok(Err(TransitionError::Conflict {
                current: current.status,
                attempted: next_status,
            }));
        }
        patch.status = Some(next_status);
        match update_task_on_checked(conn, id, Some(current.status), patch) {
            Ok(Some(updated)) => Ok(Ok(updated)),
            Ok(None) => match task_row(conn, id)? {
                Some(fresh) => Ok(Err(TransitionError::Conflict {
                    current: fresh.status,
                    attempted: next_status,
                })),
                None => Ok(Err(TransitionError::NotFound)),
            },
            Err(err) => Ok(Err(err)),
        }
    })
    .map_err(TransitionError::Db)?
}

fn update_task_on(
    conn: &Connection,
    id: &str,
    patch: UpdateOrchTaskParams,
) -> Result<Option<OrchTask>, String> {
    update_task_on_checked(conn, id, None, patch).map_err(|err| err.to_string())
}

fn update_task_on_checked(
    conn: &Connection,
    id: &str,
    expected_status: Option<OrchTaskStatus>,
    patch: UpdateOrchTaskParams,
) -> Result<Option<OrchTask>, TransitionError> {
    let Some(mut task) = task_row(conn, id).map_err(TransitionError::Db)? else {
        return Ok(None);
    };
    if let Some(expected) = expected_status {
        if task.status != expected {
            return Err(TransitionError::Conflict {
                current: task.status,
                attempted: patch.status.unwrap_or(task.status),
            });
        }
    } else if let Some(next) = patch.status {
        if task.status == OrchTaskStatus::Cancelled
            && matches!(
                next,
                OrchTaskStatus::Failed
                    | OrchTaskStatus::NeedsApproval
                    | OrchTaskStatus::Testing
                    | OrchTaskStatus::Shipping
            )
        {
            eprintln!(
                "[orchestrator] unexpected soft transition on {id}: {} -> {}",
                task.status.as_str(),
                next.as_str()
            );
        }
    }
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
    if let Some(model_source) = patch.model_source {
        task.model_source = model_source;
    }
    if let Some(work_type) = patch.work_type {
        task.work_type = opt_trimmed(work_type.as_deref()).map(|s| cap_text(&s, 64));
    }
    if let Some(routing_slot) = patch.routing_slot {
        task.routing_slot = routing_slot;
    }
    if let Some(base_routing_slot) = patch.base_routing_slot {
        task.base_routing_slot = base_routing_slot;
    }
    if let Some(reason) = patch.slot_escalation_reason {
        task.slot_escalation_reason = opt_trimmed(reason.as_deref()).map(|s| cap_text(&s, 64));
    }
    if let Some(failures) = patch.verification_failures_on_slot {
        task.verification_failures_on_slot = failures;
    }
    if let Some(is_writer) = patch.is_writer {
        task.is_writer = is_writer;
    }
    if let Some(summary) = patch.latest_summary {
        let trimmed = summary.trim();
        task.latest_summary = if trimmed.chars().count() > MAX_SUMMARY_CHARS {
            super::super::outcome_text::compact_outcome_fallback(trimmed, MAX_SUMMARY_CHARS)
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
    let safeguard_block_explicit = patch.safeguard_block.is_some();
    if let Some(block) = patch.safeguard_block {
        task.safeguard_block = block;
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
    if let Some(check) = patch.merge_check {
        task.merge_check = check;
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
    if let Some(clank_mode) = patch.clank_mode {
        task.clank_mode = clank_mode;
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
    if let Some(vault_secret_keys) = patch.vault_secret_keys {
        let mut deduped = Vec::new();
        for raw in vault_secret_keys {
            if let Ok(valid) = crate::vault::validate_vault_key(&raw) {
                if !deduped.contains(&valid) {
                    deduped.push(valid);
                }
            }
        }
        task.vault_secret_keys = deduped;
    }
    if let Some(machine_run) = patch.machine_run {
        task.machine_run = machine_run;
    }
    if matches!(
        task.status,
        OrchTaskStatus::Cancelled | OrchTaskStatus::Completed | OrchTaskStatus::Running | OrchTaskStatus::Failed
    ) {
        task.compute_paused_at = None;
    }
    if !safeguard_block_explicit
        && matches!(
            task.status,
            OrchTaskStatus::Cancelled | OrchTaskStatus::Completed | OrchTaskStatus::Running
        )
    {
        task.safeguard_block = None;
    }
    if !patch.preserve_updated_at {
        task.updated_at = now_rfc3339();
    }
    let suggested_actions_json =
        serde_json::to_string(&task.suggested_actions).map_err(|e| TransitionError::Db(e.to_string()))?;
    let run_targets_json =
        serde_json::to_string(&task.run_targets).map_err(|e| TransitionError::Db(e.to_string()))?;
    let merge_blocker_json =
        to_optional_json(task.merge_blocker.as_ref()).map_err(TransitionError::Db)?;
    let merge_check_json =
        to_optional_json(task.merge_check.as_ref()).map_err(TransitionError::Db)?;
    let machine_run_json =
        to_optional_json(task.machine_run.as_ref()).map_err(TransitionError::Db)?;
    let conflict_resolution_json =
        to_optional_json(task.conflict_resolution.as_ref()).map_err(TransitionError::Db)?;
    let loop_config_json =
        to_optional_json(task.loop_config.as_ref()).map_err(TransitionError::Db)?;
    let loop_state_json =
        to_optional_json(task.loop_state.as_ref()).map_err(TransitionError::Db)?;
    let steps_json =
        serde_json::to_string(&task.steps).map_err(|e| TransitionError::Db(e.to_string()))?;
    let vault_secret_keys_json = serde_json::to_string(&task.vault_secret_keys)
        .map_err(|e| TransitionError::Db(e.to_string()))?;
    let safeguard_block_json =
        to_optional_json(task.safeguard_block.as_ref()).map_err(TransitionError::Db)?;

    let expected_str = expected_status.map(|s| s.as_str());
    let affected = conn
        .execute(
            "UPDATE orch_tasks
             SET status = ?1, agent_id = ?2, model = ?3, work_type = ?4, routing_slot = ?5, latest_summary = ?6, current_activity = ?7, error = ?8, branch = ?9, base_branch = ?10, worktree_path = ?11, suggested_actions_json = ?12, merge_queued = ?13, merge_queued_strategy = ?14, merge_in_progress = ?15, merged_at = ?16, acknowledged_at = ?17, merge_push_error = ?18, updated_at = ?19, pre_merge_status = COALESCE(?21, pre_merge_status), auto_resumed_at = ?22, auto_resume_count = ?23, merge_blocker_json = ?24, conflict_resolution_json = ?25, preferred_agent_id = ?26, preferred_model = ?27, queued_start = CASE WHEN ?1 = 'cancelled' THEN NULL ELSE queued_start END, compute_paused_at = ?28, autonomy_mode = ?29, run_targets_json = ?30, loop_config_json = ?31, loop_state_json = ?32, node_id = ?33, requested_node_id = ?34, remote_branch_sha = ?35, base_routing_slot = ?36, slot_escalation_reason = ?37, verification_failures_on_slot = ?38, is_writer = ?39, vault_secret_keys_json = ?40, merge_check_json = ?41, machine_run_json = ?42, steps_json = ?43, clank_mode = ?44, model_source = ?45, safeguard_block_json = ?46
             WHERE id = ?20 AND (?47 IS NULL OR status = ?47)",
            params![
                task.status.as_str(),
                task.agent_id,
                task.model,
                task.work_type,
                task.routing_slot.map(|s| s.as_str()),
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
                task.remote_branch_sha,
                task.base_routing_slot.map(|s| s.as_str()),
                task.slot_escalation_reason,
                task.verification_failures_on_slot as i64,
                if task.is_writer { 1i64 } else { 0i64 },
                vault_secret_keys_json,
                merge_check_json,
                machine_run_json,
                steps_json,
                task.clank_mode.as_str(),
                task.model_source.map(ModelSource::as_str),
                safeguard_block_json,
                expected_str
            ],
        )
        .map_err(|e| TransitionError::Db(e.to_string()))?;
    if affected == 0 {
        return Ok(None);
    }
    // why: re-read so computed columns reflect the patch.
    task_row(conn, id).map_err(TransitionError::Db)
}


pub fn update_task_steps(db: &Database, id: &str, steps: &[OrchTaskStep]) -> Result<(), String> {
    let steps_json = serde_json::to_string(steps).map_err(|e| e.to_string())?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_tasks SET steps_json = ?2 WHERE id = ?1",
            params![id, steps_json],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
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
        conn.execute(
            "DELETE FROM orch_clank_slices WHERE lead_task_id = ?1",
            params![id],
        )
        .map_err(|e| format!("delete clank slices: {e}"))?;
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

pub fn append_source_task_id(
    db: &Database,
    task_id: &str,
    source_id: &str,
) -> Result<Option<OrchTask>, String> {
    let source = source_id.trim();
    if source.is_empty() || source == task_id {
        return Ok(None);
    }
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let raw: Option<String> = tx
            .query_row(
                "SELECT source_task_ids_json FROM orch_tasks WHERE id = ?1",
                params![task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let mut sources: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        if sources.len() >= 16 || sources.iter().any(|existing| existing == source) {
            return Ok(None);
        }
        sources.push(source.to_string());
        let encoded = serde_json::to_string(&sources).unwrap_or_else(|_| "[]".to_string());
        tx.execute(
            "UPDATE orch_tasks SET source_task_ids_json = ?2, updated_at = ?3 WHERE id = ?1",
            params![task_id, encoded, now_rfc3339()],
        )
        .map_err(|e| e.to_string())?;
        let updated = tx
            .query_row(
                &format!("SELECT {TASK_COLS} FROM orch_tasks WHERE id = ?1"),
                params![task_id],
                row_to_task,
            )
            .optional()
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(updated)
    })
}

pub fn add_task_vault_secret_key(
    db: &Database,
    task_id: &str,
    key: &str,
) -> Result<Vec<String>, String> {
    let valid_key = crate::vault::validate_vault_key(key)?;
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let raw: Option<String> = tx
            .query_row(
                "SELECT vault_secret_keys_json FROM orch_tasks WHERE id = ?1",
                params![task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(raw) = raw else {
            return Err(format!("Task '{task_id}' not found"));
        };
        let mut keys: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        if !keys.iter().any(|existing| existing == &valid_key) {
            keys.push(valid_key);
            let encoded = serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string());
            tx.execute(
                "UPDATE orch_tasks SET vault_secret_keys_json = ?2, updated_at = ?3 WHERE id = ?1",
                params![task_id, encoded, now_rfc3339()],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(keys)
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

