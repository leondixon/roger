use super::catalog::{raise_ticket_counter, Subject};
use super::requests::{holds_changes_for, remember};
use super::wire::Request;
use crate::app::ServerState;
use crate::coordination::orchestrator::types::OrchTaskStatus;
use crate::coordination::orchestrator::{store, OrchEvent};
use crate::events::ServerEvent;
use crate::ticket_prefix::generate_ticket_prefix;
use roger_sync::{Applied, Change, Hooks, Journal, Refusal, RefusalReason, SyncError};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub struct Arrivals;

type Step<T> = Result<T, SyncError>;

fn domain(message: String) -> SyncError {
    SyncError::Domain(message)
}

impl Hooks for Arrivals {
    fn make_room(&self, conn: &Connection, change: &Change) -> Step<()> {
        let Some(row) = change.row.as_ref() else {
            return Ok(());
        };
        match change.table.as_str() {
            "orch_tasks" => {
                if let Some(number) = row.get("ticket_number").and_then(Value::as_i64) {
                    let holder: Option<String> = conn
                        .query_row(
                            "SELECT id FROM orch_tasks WHERE ticket_number=?1 AND id<>?2",
                            params![number, change.id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(holder) = holder {
                        renumber(conn, &holder, number)?;
                    }
                }
                Ok(())
            }
            "projects" => {
                let prefix = row.get("ticket_prefix").and_then(Value::as_str);
                let name = row.get("name").and_then(Value::as_str);
                let same: Option<(String, String)> = conn
                    .query_row(
                        "SELECT id, name FROM projects WHERE ticket_prefix=?1 AND id<>?2",
                        params![prefix, change.id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let is_here: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
                    [&change.id],
                    |r| r.get(0),
                )?;
                match (same, name) {
                    // why: two projects that both exist already are different, whatever their names.
                    (Some((mine, my_name)), Some(name))
                        if !is_here && my_name.trim().eq_ignore_ascii_case(name.trim()) =>
                    {
                        join_projects(conn, &mine, &change.id)
                    }
                    (Some((mine, my_name)), _) => new_prefix(conn, &mine, &my_name),
                    (None, _) => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    fn keep_deleted(&self, conn: &Connection, change: &Change) -> Step<bool> {
        if change.table != "orch_tasks" {
            return Ok(false);
        }
        Ok(holds_changes_for(conn, &change.id)?)
    }
}

/// why: the hub keeps its number, so the thread that arrives second takes the next free one.
fn renumber(conn: &Connection, task_id: &str, taken: i64) -> Step<()> {
    let next: i64 = conn.query_row(
        "SELECT max(?1, (SELECT COALESCE(max(ticket_number),0) FROM orch_tasks),
                    (SELECT COALESCE(max(last),0) FROM orch_ticket_counter)) + 1",
        [taken],
        |r| r.get(0),
    )?;
    conn.execute(
        "UPDATE orch_tasks SET ticket_number=?2 WHERE id=?1",
        params![task_id, next],
    )?;
    raise_ticket_counter(conn).map_err(domain)
}

fn new_prefix(conn: &Connection, id: &str, name: &str) -> Step<()> {
    let used: HashSet<String> = conn
        .prepare("SELECT ticket_prefix FROM projects")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let prefix = generate_ticket_prefix(name, &used, &HashSet::new());
    conn.execute(
        "UPDATE projects SET ticket_prefix=?2 WHERE id=?1",
        params![id, prefix],
    )?;
    Ok(())
}

/// why: the same project added on two Macs must become one, keeping this Mac's folder for it.
fn join_projects(conn: &Connection, mine: &str, theirs: &str) -> Step<()> {
    conn.execute_batch("PRAGMA defer_foreign_keys=ON")?;
    conn.execute(
        "INSERT OR REPLACE INTO sync_adopted SELECT ?2, path, default_node_id FROM projects WHERE id=?1",
        [mine, theirs],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO sync_adopted_repos(project_id, repo_id, path)
         SELECT ?2, repo_id, path FROM workspace_repos WHERE project_id=?1 AND path<>''",
        [mine, theirs],
    )?;
    for table in [
        "orch_tasks",
        "chats",
        "orch_standalone_chats",
        "orch_routing_feedback",
        "work_items",
    ] {
        conn.execute(
            &format!("UPDATE {table} SET project_id=?2 WHERE project_id=?1"),
            [mine, theirs],
        )?;
    }
    conn.execute("DELETE FROM projects WHERE id=?1", [mine])?;
    Ok(())
}

fn join_single_github_projects(conn: &Connection, prefer_remote: bool) -> Step<()> {
    let mut stmt = conn.prepare(
        "SELECT r.project_id, lower(trim(r.github_repo)), COALESCE(s.source, '')
         FROM workspace_repos r
         LEFT JOIN sync_rows s ON s.tbl='projects' AND s.row_id=r.project_id AND s.deleted=0
         WHERE r.github_repo IS NOT NULL
           AND trim(r.github_repo) <> ''
           AND (SELECT COUNT(*) FROM workspace_repos r2 WHERE r2.project_id = r.project_id) = 1
         ORDER BY r.project_id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (project_id, gh_lower, source) in rows {
        groups
            .entry(gh_lower)
            .or_default()
            .push((project_id, source));
    }

    for members in groups.into_values() {
        if members.len() < 2 {
            continue;
        }
        let keeper_idx = if prefer_remote {
            let Some(idx) = members.iter().position(|(_, src)| !src.is_empty()) else {
                continue;
            };
            idx
        } else {
            members
                .iter()
                .position(|(_, src)| src.is_empty())
                .unwrap_or(0)
        };
        let keeper = members[keeper_idx].0.clone();
        for (idx, (project_id, source)) in members.into_iter().enumerate() {
            if idx == keeper_idx {
                continue;
            }
            if prefer_remote && !source.is_empty() {
                continue;
            }
            join_projects(conn, &project_id, &keeper)?;
        }
    }
    Ok(())
}

pub fn finish_joining(conn: &Connection, prefer_remote: bool) -> Step<()> {
    join_single_github_projects(conn, prefer_remote)?;
    conn.execute_batch(
        "UPDATE projects
         SET path = CASE WHEN a.path <> '' THEN a.path ELSE projects.path END,
             default_node_id = COALESCE(a.default_node_id, projects.default_node_id)
         FROM sync_adopted a WHERE a.project_id=projects.id;
         DELETE FROM sync_adopted WHERE project_id IN (SELECT id FROM projects);
         UPDATE workspace_repos
         SET path = a.path
         FROM sync_adopted_repos a
         WHERE a.project_id = workspace_repos.project_id
           AND a.repo_id = workspace_repos.repo_id
           AND a.path <> '';
         DELETE FROM sync_adopted_repos
         WHERE EXISTS (
             SELECT 1 FROM workspace_repos r
             WHERE r.project_id = sync_adopted_repos.project_id
               AND r.repo_id = sync_adopted_repos.repo_id
         );
         UPDATE workspace_repos
         SET path = (SELECT p.path FROM projects p WHERE p.id = workspace_repos.project_id)
         WHERE is_main = 1
           AND path = ''
           AND EXISTS (
               SELECT 1 FROM projects p
               WHERE p.id = workspace_repos.project_id AND p.path <> ''
           );
         DELETE FROM sync_adopted_repos
         WHERE repo_id LIKE 'local-%'
           AND EXISTS (
               SELECT 1 FROM workspace_repos r
               WHERE r.project_id = sync_adopted_repos.project_id AND r.is_main = 1
           );",
    )?;
    raise_ticket_counter(conn).map_err(domain)
}

/// why: the hub's row stands, so the refused one here has to give way before it is sent again.
pub fn give_way(journal: &Journal, conn: &Connection, refusals: &[Refusal]) -> Step<()> {
    for refused in refusals {
        if refused.reason == RefusalReason::NotYours && refused.table == "orch_tasks" {
            follow_first_keeper(journal, conn, &refused.id)?;
        }
    }
    for refused in refusals.iter().filter(|r| r.reason == RefusalReason::Taken) {
        match refused.table.as_str() {
            "orch_tasks" => {
                let number: Option<i64> = conn
                    .query_row(
                        "SELECT ticket_number FROM orch_tasks WHERE id=?1",
                        [&refused.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(number) = number {
                    renumber(conn, &refused.id, number)?;
                }
            }
            "projects" => {
                let name: Option<String> = conn
                    .query_row(
                        "SELECT name FROM projects WHERE id=?1",
                        [&refused.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(name) = name {
                    new_prefix(conn, &refused.id, &name)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// why: two Macs may both keep a thread that was deleted; the first to reach the hub is its home,
/// and what was waiting on the other goes there. Once a person has decided here, theirs stays.
fn follow_first_keeper(journal: &Journal, conn: &Connection, task_id: &str) -> Step<()> {
    let waiting: Option<String> = conn
        .query_row(
            "SELECT c.request_json FROM sync_clashes c JOIN orch_decisions d ON d.id=c.decision_id
             WHERE d.task_id=?1 AND c.kind='removed' AND d.status='pending'",
            [task_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(waiting) = waiting else {
        return Ok(());
    };
    journal.give_up(conn, "orch_tasks", task_id)?;
    for request in serde_json::from_str::<Vec<Request>>(&waiting)? {
        remember(conn, &request).map_err(domain)?;
    }
    Ok(())
}

/// why: sent straight to the window, because publish_event would record it and write summaries again.
pub fn announce(state: &ServerState, applied: &Applied) -> Result<(), String> {
    let send = |event| state.events.publish(ServerEvent::OrchestratorEvent(event));
    let mut tasks = BTreeSet::new();
    let mut later = Vec::new();
    for change in &applied.changes {
        match change.table.as_str() {
            "orch_tasks" if change.row.is_none() => send(OrchEvent::TaskDeleted {
                task_id: change.id.clone(),
                title: String::new(),
                merged: false,
            }),
            "orch_tasks" => {
                tasks.insert(change.id.clone());
            }
            "orch_decisions" | "orch_artifacts" | "orch_task_messages" => later.push(change),
            "orch_queued_messages" | "orch_task_waits" => {
                if let Some(id) = change.row.as_ref().and_then(|r| r["task_id"].as_str()) {
                    tasks.insert(id.to_string());
                }
            }
            "orch_artifact_annotations" => {
                let artifact = change.row.as_ref().and_then(|r| r["artifact_id"].as_str());
                if let Some(artifact) = artifact {
                    artifact_changed(state, artifact)?;
                }
            }
            _ => {}
        }
    }
    for id in tasks {
        if let Some(task) = store::get_task(&state.db, &id)? {
            send(OrchEvent::TaskUpdated { task });
        }
    }
    for change in later {
        let Some(row) = &change.row else { continue };
        let task = match row.get("task_id").and_then(Value::as_str) {
            Some(id) => store::get_task(&state.db, id)?,
            None => None,
        };
        let Some(task) = task else { continue };
        match change.table.as_str() {
            "orch_decisions" => {
                let Some(decision) = store::get_decision(&state.db, &change.id)? else {
                    continue;
                };
                let task_title = task.title;
                send(if decision.status == "pending" {
                    OrchEvent::DecisionRequested {
                        decision,
                        task_title,
                        artifacts: Vec::new(),
                    }
                } else {
                    OrchEvent::DecisionResolved {
                        decision,
                        task_title,
                    }
                });
            }
            "orch_artifacts" => artifact_changed(state, &change.id)?,
            _ => {
                let said = row.get("role").and_then(Value::as_str) == Some("assistant");
                if said
                    && !matches!(
                        task.status,
                        OrchTaskStatus::Running | OrchTaskStatus::Queued
                    )
                {
                    send(OrchEvent::TaskTurnFinished {
                        task_id: task.id,
                        title: task.title,
                        summary: task.latest_summary,
                        assistant_message: row
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn artifact_changed(state: &ServerState, id: &str) -> Result<(), String> {
    let Some(artifact) = store::get_artifact(&state.db, id)? else {
        return Ok(());
    };
    let task_title = store::get_task(&state.db, &artifact.task_id)?
        .map(|t| t.title)
        .unwrap_or_default();
    state
        .events
        .publish(ServerEvent::OrchestratorEvent(OrchEvent::ArtifactUpdated {
            artifact,
            task_title,
            by_roger: false,
        }));
    Ok(())
}

pub fn announce_deleted(state: &ServerState, id: &str) {
    state
        .events
        .publish(ServerEvent::OrchestratorEvent(OrchEvent::TaskDeleted {
            task_id: id.to_string(),
            title: String::new(),
            merged: false,
        }));
}

pub fn announce_subject(state: &ServerState, subject: Subject, id: &str) -> Result<(), String> {
    let applied = Applied {
        changes: state
            .db
            .with_conn(|conn| subject.task_id(conn, id))?
            .map(|task_id| Change {
                table: "orch_tasks".to_string(),
                id: task_id,
                home: String::new(),
                row: Some(serde_json::Map::new()),
            })
            .into_iter()
            .collect(),
        kept: Vec::new(),
    };
    announce(state, &applied)?;
    if subject == Subject::Artifact {
        artifact_changed(state, id)?;
    }
    Ok(())
}
