//! Which threads a thread is waiting for, and when each of them counts as done. Nothing here starts
//! a turn: the callers decide what a release leads to.

use super::store::now_rfc3339;
use crate::db::Database;
use rusqlite::{params, types::Type, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitRule {
    /// The user dealt with the other thread: merged, closed, cancelled or discarded it. A failed
    /// thread can still be resumed, so it is not settled.
    Settled,
    LinearSettled,
    /// The other thread's agent is no longer working, whatever the outcome.
    Finished,
    AutofixMerged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutofixClaim {
    Claimed,
    OverCap,
    AlreadyHandled,
}

macro_rules! settled_outcome_sql {
    () => {
        "CASE WHEN t.id IS NULL THEN 'discarded'
                      WHEN t.status = 'cancelled' THEN 'cancelled'
                      WHEN t.status = 'completed' AND t.merged_at IS NOT NULL THEN 'merged'
                      WHEN t.status = 'completed' AND t.acknowledged_at IS NOT NULL THEN 'closed' END"
    };
}
pub(super) use settled_outcome_sql;

/// why: A macro so that queries over tasks can stay constants.
macro_rules! finished_outcome_sql {
    () => {
        "CASE WHEN t.id IS NULL THEN 'discarded'
                      WHEN t.status = 'cancelled' THEN 'cancelled'
                      WHEN t.status = 'failed' THEN 'failed'
                      WHEN t.status = 'paused' THEN 'stopped'
                      WHEN t.status IN ('completed', 'ready_to_ship') THEN 'finished' END"
    };
}
pub(super) use finished_outcome_sql;

impl WaitRule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Settled => "settled",
            Self::LinearSettled => "linear_settled",
            Self::Finished => "finished",
            Self::AutofixMerged => "autofix_merged",
        }
    }

    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "settled" => Ok(Self::Settled),
            "linear_settled" => Ok(Self::LinearSettled),
            "finished" => Ok(Self::Finished),
            "autofix_merged" => Ok(Self::AutofixMerged),
            other => Err(format!("Unknown wait rule '{other}'")),
        }
    }

    /// SQL for how the thread in `t` (an `orch_tasks` row, all NULL once discarded) ended, or NULL
    /// while it still has to be waited for.
    pub fn outcome_sql(self) -> &'static str {
        match self {
            Self::Settled | Self::AutofixMerged => settled_outcome_sql!(),
            Self::LinearSettled => "NULL",
            Self::Finished => finished_outcome_sql!(),
        }
    }
}

/// Outlives the thread it waits for, so `waits_for_title` is still known after a discard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub task_id: String,
    pub waits_for_id: String,
    pub waits_for_title: String,
    pub rule: WaitRule,
    /// The user stopped the waiting thread, so it must not start again by itself.
    pub held: bool,
    pub created_at: String,
    pub released_at: Option<String>,
    /// How the other thread ended, or `removed` when the wait was dropped. Set on release.
    pub outcome: Option<String>,
}

fn query(conn: &Connection, filter: &str, args: &[&str]) -> Result<Vec<Wait>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT task_id, waits_for_id, waits_for_title, rule, held, created_at, released_at,
                    outcome
             FROM orch_task_waits WHERE {filter} ORDER BY created_at, rowid"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args), |r| {
            let rule: String = r.get(3)?;
            Ok(Wait {
                task_id: r.get(0)?,
                waits_for_id: r.get(1)?,
                waits_for_title: r.get(2)?,
                rule: WaitRule::parse(&rule).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(3, Type::Text, e.into())
                })?,
                held: r.get(4)?,
                created_at: r.get(5)?,
                released_at: r.get(6)?,
                outcome: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The thread's waits, released ones included until they are cleared.
pub fn waits_of(db: &Database, task_id: &str, rule: WaitRule) -> Result<Vec<Wait>, String> {
    db.with_conn(|conn| {
        query(
            conn,
            "task_id = ?1 AND rule = ?2",
            &[task_id, rule.as_str()],
        )
    })
}

/// Open waits of other threads on this one.
pub fn waits_on(db: &Database, waits_for_id: &str, rule: WaitRule) -> Result<Vec<Wait>, String> {
    db.with_conn(|conn| {
        query(
            conn,
            "waits_for_id = ?1 AND rule = ?2 AND released_at IS NULL",
            &[waits_for_id, rule.as_str()],
        )
    })
}

/// Every open wait under one rule, for sweeps after a restart.
pub fn open_waits(db: &Database, rule: WaitRule) -> Result<Vec<Wait>, String> {
    let here = "rule = ?1 AND released_at IS NULL
        AND NOT EXISTS (SELECT 1 FROM orch_tasks t
                        WHERE t.id = orch_task_waits.task_id AND t.home_machine_id IS NOT NULL)";
    db.with_conn(|conn| query(conn, here, &[rule.as_str()]))
}

fn reaches(open: &[Wait], start: &str, target: &str) -> bool {
    let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
    for wait in open {
        next.entry(&wait.task_id)
            .or_default()
            .push(&wait.waits_for_id);
    }
    let mut seen = HashSet::from([start]);
    let mut queue = vec![start];
    while let Some(id) = queue.pop() {
        if id == target {
            return true;
        }
        for &id in next.get(id).into_iter().flatten() {
            if seen.insert(id) {
                queue.push(id);
            }
        }
    }
    false
}

/// Adds every wait or none. Waiting again for a thread reopens its earlier wait. Refuses a thread
/// that is already done under `rule`: nothing would release that wait later.
pub fn add_waits(
    db: &Database,
    task_id: &str,
    waits_for: &[String],
    rule: WaitRule,
) -> Result<(), String> {
    db.with_conn(|conn| {
        let look_up = |id: &str| -> Result<(String, Option<String>), String> {
            conn.query_row(
                &format!("SELECT t.title, {} FROM orch_tasks t WHERE t.id = ?1", rule.outcome_sql()),
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Thread '{id}' not found"))
        };
        let (title, _) = look_up(task_id)?;
        let open = query(conn, "released_at IS NULL", &[])?;
        let now = now_rfc3339();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for id in waits_for {
            let (target, outcome) = look_up(id)?;
            if id == task_id {
                return Err(format!("“{title}” can't wait for itself"));
            }
            if let Some(outcome) = outcome {
                return Err(format!("“{target}” is already {outcome}, so there is nothing to wait for"));
            }
            if reaches(&open, id, task_id) {
                return Err(format!("“{target}” is already waiting for “{title}”"));
            }
            tx.execute(
                "INSERT INTO orch_task_waits (task_id, waits_for_id, waits_for_title, rule, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (task_id, waits_for_id) DO UPDATE SET
                     waits_for_title = excluded.waits_for_title, rule = excluded.rule, held = 0,
                     require_merge = CASE WHEN released_at IS NULL THEN require_merge ELSE 0 END,
                     created_at = excluded.created_at, released_at = NULL, outcome = NULL",
                params![task_id, id, target, rule.as_str(), now],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    })
}

/// why: The other thread may already have ended or be gone, so its title is passed in.
pub fn add_merge_waits(db: &Database, task_id: &str, blockers: &[(String, String)]) -> Result<(), String> {
    db.with_conn(|conn| {
        let now = now_rfc3339();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for (id, title) in blockers {
            tx.execute(
                "INSERT INTO orch_task_waits (task_id, waits_for_id, waits_for_title, rule, created_at, require_merge)
                 VALUES (?1, ?2, ?3, 'settled', ?4, 1)
                 ON CONFLICT (task_id, waits_for_id) DO UPDATE SET
                     waits_for_title = excluded.waits_for_title, rule = 'settled', held = 0,
                     require_merge = 1, created_at = excluded.created_at, released_at = NULL,
                     outcome = NULL",
                params![task_id, id, title, now],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    })
}

fn has_open(conn: &Connection, task_id: &str, rule: WaitRule) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM orch_task_waits
                        WHERE task_id = ?1 AND rule = ?2 AND released_at IS NULL)",
        params![task_id, rule.as_str()],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

fn has_open_hold(conn: &Connection, task_id: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM orch_task_waits
                        WHERE task_id = ?1 AND rule IN ('settled', 'linear_settled')
                          AND released_at IS NULL)",
        params![task_id],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

pub fn add_linear_waits(
    db: &Database,
    task_id: &str,
    blockers: &[(String, String)],
) -> Result<(), String> {
    db.with_conn(|conn| {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM orch_tasks WHERE id = ?1)",
                params![task_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err(format!("Thread '{task_id}' not found"));
        }
        let now = now_rfc3339();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        for (raw_key, raw_title) in blockers {
            let key = raw_key.trim().to_ascii_uppercase();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let title = raw_title.trim();
            let display = if title.is_empty() { key.as_str() } else { title };
            tx.execute(
                "INSERT INTO orch_task_waits (task_id, waits_for_id, waits_for_title, rule, held, created_at, released_at, outcome)
                 VALUES (?1, ?2, ?3, 'linear_settled', 0, ?4, NULL, NULL)
                 ON CONFLICT (task_id, waits_for_id) DO UPDATE SET
                     waits_for_title = excluded.waits_for_title, rule = 'linear_settled', held = 0,
                     created_at = excluded.created_at, released_at = NULL, outcome = NULL",
                params![task_id, key, display, now],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    })
}

pub fn open_linear_waits(db: &Database) -> Result<Vec<Wait>, String> {
    open_waits(db, WaitRule::LinearSettled)
}

pub fn release_linear_wait(
    db: &Database,
    task_id: &str,
    key: &str,
    outcome: &str,
) -> Result<bool, String> {
    let upper = key.trim().to_ascii_uppercase();
    db.with_conn(|conn| {
        let updated = conn
            .execute(
                "UPDATE orch_task_waits SET released_at = ?3, outcome = ?4, held = 0
                 WHERE task_id = ?1 AND waits_for_id = ?2 AND rule = 'linear_settled'
                   AND released_at IS NULL",
                params![task_id, upper, now_rfc3339(), outcome],
            )
            .map_err(|e| e.to_string())?;
        Ok(updated > 0 && !has_open_hold(conn, task_id)?)
    })
}

pub fn release_linear_waits_for_key(
    db: &Database,
    key: &str,
    outcome: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    let upper = key.trim().to_ascii_uppercase();
    db.with_conn(|conn| {
        let waiting = query(
            conn,
            "waits_for_id = ?1 AND rule = 'linear_settled' AND released_at IS NULL",
            &[&upper],
        )?;
        if waiting.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        conn.execute(
            "UPDATE orch_task_waits SET released_at = ?2, outcome = ?3, held = 0
             WHERE waits_for_id = ?1 AND rule = 'linear_settled' AND released_at IS NULL",
            params![upper, now_rfc3339(), outcome],
        )
        .map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        let mut affected = Vec::new();
        let mut freed = Vec::new();
        for wait in waiting {
            if seen.insert(wait.task_id.clone()) {
                if !has_open_hold(conn, &wait.task_id)? {
                    freed.push(wait.task_id.clone());
                }
                affected.push(wait.task_id);
            }
        }
        Ok((affected, freed))
    })
}

pub fn remove_hold_waits(
    db: &Database,
    task_id: &str,
    waits_for_id: Option<&str>,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let removed = match waits_for_id {
            None => conn
                .execute(
                    "UPDATE orch_task_waits SET released_at = ?2, outcome = 'removed', held = 0
                     WHERE task_id = ?1 AND rule IN ('settled', 'linear_settled')
                       AND released_at IS NULL",
                    params![task_id, now_rfc3339()],
                )
                .map_err(|e| e.to_string())?,
            Some(id) => {
                let trimmed = id.trim();
                let upper = trimmed.to_ascii_uppercase();
                conn.execute(
                    "UPDATE orch_task_waits SET released_at = ?4, outcome = 'removed', held = 0
                     WHERE task_id = ?1 AND rule IN ('settled', 'linear_settled')
                       AND (waits_for_id = ?2 OR (rule = 'linear_settled' AND waits_for_id = ?3))
                       AND released_at IS NULL",
                    params![task_id, trimmed, upper, now_rfc3339()],
                )
                .map_err(|e| e.to_string())?
            }
        };
        Ok(removed > 0 && !has_open_hold(conn, task_id)?)
    })
}

pub fn clear_released_holds(db: &Database, task_id: &str) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM orch_task_waits
             WHERE task_id = ?1 AND rule IN ('settled', 'linear_settled')
               AND released_at IS NOT NULL",
            params![task_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

/// Releases the open waits on a thread that is done under `rule`. Returns the waiting threads that
/// have no open wait under `rule` left; each is returned once.
pub fn mark_done(db: &Database, waits_for_id: &str, rule: WaitRule) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let outcome: Option<String> = conn
            .query_row(
                &format!(
                    "SELECT {} FROM (SELECT ?1 AS id) w LEFT JOIN orch_tasks t ON t.id = w.id",
                    rule.outcome_sql()
                ),
                params![waits_for_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let Some(outcome) = outcome else {
            return Ok(Vec::new());
        };
        let releasable = if outcome == "merged" {
            "waits_for_id = ?1 AND rule = ?2 AND released_at IS NULL"
        } else {
            "waits_for_id = ?1 AND rule = ?2 AND released_at IS NULL AND require_merge = 0"
        };
        let waiting = query(conn, releasable, &[waits_for_id, rule.as_str()])?;
        conn.execute(
            &format!(
                "UPDATE orch_task_waits SET released_at = ?3, outcome = ?4, held = 0
                 WHERE {releasable}"
            ),
            params![waits_for_id, rule.as_str(), now_rfc3339(), outcome],
        )
        .map_err(|e| e.to_string())?;
        let mut free = Vec::new();
        for wait in waiting {
            let still_open = if matches!(rule, WaitRule::Settled | WaitRule::LinearSettled) {
                has_open_hold(conn, &wait.task_id)?
            } else {
                has_open(conn, &wait.task_id, rule)?
            };
            if !still_open {
                free.push(wait.task_id);
            }
        }
        Ok(free)
    })
}

pub fn mark_autofix_pending_reload(db: &Database, waits_for_id: &str) -> Result<Vec<String>, String> {
    db.with_conn(|conn| {
        let waiting = query(
            conn,
            "waits_for_id = ?1 AND rule = 'autofix_merged' AND released_at IS NULL",
            &[waits_for_id],
        )?;
        if waiting.is_empty() {
            return Ok(Vec::new());
        }
        conn.execute(
            "UPDATE orch_task_waits SET released_at = ?2, outcome = 'merged_pending_reload', held = 0
             WHERE waits_for_id = ?1 AND rule = 'autofix_merged' AND released_at IS NULL",
            params![waits_for_id, now_rfc3339()],
        )
        .map_err(|e| e.to_string())?;
        Ok(waiting.into_iter().map(|w| w.task_id).collect())
    })
}

pub fn pending_reload_autofix_waits(db: &Database) -> Result<Vec<Wait>, String> {
    let here = "rule = 'autofix_merged' AND outcome = 'merged_pending_reload'
        AND NOT EXISTS (SELECT 1 FROM orch_tasks t
                        WHERE t.id = orch_task_waits.task_id AND t.home_machine_id IS NOT NULL)";
    db.with_conn(|conn| query(conn, here, &[]))
}

pub fn set_autofix_outcome(
    db: &Database,
    task_id: &str,
    waits_for_id: &str,
    outcome: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let updated = conn
            .execute(
                "UPDATE orch_task_waits
                 SET released_at = COALESCE(released_at, ?3), outcome = ?4, held = 0
                 WHERE task_id = ?1 AND waits_for_id = ?2 AND rule = 'autofix_merged'",
                params![task_id, waits_for_id, now_rfc3339(), outcome],
            )
            .map_err(|e| e.to_string())?;
        Ok(updated > 0)
    })
}

pub fn claim_autofix_revival(
    db: &Database,
    task_id: &str,
    waits_for_id: &str,
    max_revives: i64,
) -> Result<AutofixClaim, String> {
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let prior: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM orch_task_waits
                 WHERE task_id = ?1 AND rule = 'autofix_merged' AND outcome = 'revived'",
                params![task_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let now = now_rfc3339();
        if prior >= max_revives {
            tx.execute(
                "UPDATE orch_task_waits
                 SET released_at = COALESCE(released_at, ?3), outcome = 'skipped', held = 0
                 WHERE task_id = ?1 AND waits_for_id = ?2 AND rule = 'autofix_merged'
                   AND (released_at IS NULL OR outcome IN ('merged', 'merged_pending_reload'))",
                params![task_id, waits_for_id, now],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(AutofixClaim::OverCap);
        }
        let updated = tx
            .execute(
                "UPDATE orch_task_waits
                 SET released_at = COALESCE(released_at, ?3), outcome = 'revived', held = 0
                 WHERE task_id = ?1 AND waits_for_id = ?2 AND rule = 'autofix_merged'
                   AND (released_at IS NULL OR outcome IN ('merged', 'merged_pending_reload'))",
                params![task_id, waits_for_id, now],
            )
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(if updated > 0 {
            AutofixClaim::Claimed
        } else {
            AutofixClaim::AlreadyHandled
        })
    })
}

/// Releases all of a thread's open waits together, once every thread it waits for is done at the
/// same time and none is held. `true` for the one caller that released them.
pub fn release_if_all_done(db: &Database, task_id: &str, rule: WaitRule) -> Result<bool, String> {
    let outcome = format!(
        "(SELECT {} FROM (SELECT w.waits_for_id AS id) x LEFT JOIN orch_tasks t ON t.id = x.id)",
        rule.outcome_sql()
    );
    db.with_conn(|conn| {
        conn.execute(
            &format!(
                "UPDATE orch_task_waits AS w SET released_at = ?3, outcome = {outcome}
                 WHERE w.task_id = ?1 AND w.rule = ?2 AND w.released_at IS NULL
                   AND NOT EXISTS (
                     SELECT 1 FROM orch_task_waits w
                     WHERE w.task_id = ?1 AND w.rule = ?2 AND w.released_at IS NULL
                       AND (w.held OR {outcome} IS NULL))"
            ),
            params![task_id, rule.as_str(), now_rfc3339()],
        )
        .map(|released| released > 0)
        .map_err(|e| e.to_string())
    })
}

/// Drops the wait on one thread, or on all of them. `true` when that released the last open wait
/// under `rule`.
pub fn remove_waits(
    db: &Database,
    task_id: &str,
    waits_for_id: Option<&str>,
    rule: WaitRule,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let removed = conn
            .execute(
                "UPDATE orch_task_waits SET released_at = ?4, outcome = 'removed', held = 0
                 WHERE task_id = ?1 AND rule = ?2 AND waits_for_id = COALESCE(?3, waits_for_id)
                   AND released_at IS NULL",
                params![task_id, rule.as_str(), waits_for_id, now_rfc3339()],
            )
            .map_err(|e| e.to_string())?;
        let still_open = if matches!(rule, WaitRule::Settled | WaitRule::LinearSettled) {
            has_open_hold(conn, task_id)?
        } else {
            has_open(conn, task_id, rule)?
        };
        Ok(removed > 0 && !still_open)
    })
}

pub fn set_held(db: &Database, task_id: &str, rule: WaitRule, held: bool) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE orch_task_waits SET held = ?3
             WHERE task_id = ?1 AND rule = ?2 AND released_at IS NULL",
            params![task_id, rule.as_str(), held],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

pub fn clear_held_for(
    db: &Database,
    task_id: &str,
    waits_for_id: &str,
    rule: WaitRule,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let updated = conn
            .execute(
                "UPDATE orch_task_waits SET held = 0
                 WHERE task_id = ?1 AND rule = ?2 AND released_at IS NULL AND held = 1
                   AND (
                     waits_for_id = ?3
                     OR EXISTS (
                       SELECT 1 FROM orch_tasks t
                       WHERE t.id = orch_task_waits.waits_for_id
                         AND t.status IN ('completed', 'ready_to_ship', 'failed', 'cancelled')
                     )
                   )",
                params![task_id, rule.as_str(), waits_for_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(updated > 0)
    })
}

/// Forgets the thread's released waits.
#[cfg(test)]
pub fn clear_released(db: &Database, task_id: &str, rule: WaitRule) -> Result<(), String> {
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM orch_task_waits
             WHERE task_id = ?1 AND rule = ?2 AND released_at IS NOT NULL",
            params![task_id, rule.as_str()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::super::store::{
        create_task, delete_task, update_task, CreateOrchTaskParams, UpdateOrchTaskParams,
    };
    use super::super::types::OrchTaskStatus;
    use super::WaitRule::{Finished, Settled};
    use super::*;

    struct TestDb {
        db: Database,
        dir: std::path::PathBuf,
    }

    impl Drop for TestDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn test_db() -> TestDb {
        let dir = std::env::temp_dir().join(format!("roger-waits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        TestDb {
            db: Database::open(&dir).unwrap(),
            dir,
        }
    }

    impl TestDb {
        fn thread(&self, title: &str) -> String {
            let params = CreateOrchTaskParams {
                title: title.into(),
                ..Default::default()
            };
            create_task(&self.db, params).unwrap().id
        }

        fn patch(&self, id: &str, patch: UpdateOrchTaskParams) {
            update_task(&self.db, id, patch).unwrap().unwrap();
        }

        fn status(&self, id: &str, status: OrchTaskStatus) {
            let patch = UpdateOrchTaskParams {
                status: Some(status),
                ..Default::default()
            };
            self.patch(id, patch);
        }

        fn outcomes(&self, id: &str, rule: WaitRule) -> Vec<(String, Option<String>)> {
            waits_of(&self.db, id, rule)
                .unwrap()
                .into_iter()
                .map(|w| (w.waits_for_title, w.outcome))
                .collect()
        }
    }

    fn some(raw: &str) -> Option<String> {
        Some(raw.to_string())
    }

    #[test]
    fn a_failed_thread_is_finished_but_not_settled() {
        let t = test_db();
        let done = |status, rule: WaitRule, merged: bool, closed: bool| {
            let (waiting, id) = (t.thread("Waiting"), t.thread("A"));
            add_waits(&t.db, &waiting, std::slice::from_ref(&id), rule).unwrap();
            t.patch(
                &id,
                UpdateOrchTaskParams {
                    status: Some(status),
                    merged_at: Some(merged.then(now_rfc3339)),
                    acknowledged_at: Some(closed.then(now_rfc3339)),
                    ..Default::default()
                },
            );
            let free = mark_done(&t.db, &id, rule).unwrap();
            let outcome = t.outcomes(&waiting, rule).remove(0).1;
            assert_eq!(free.is_empty(), outcome.is_none());
            outcome
        };
        use OrchTaskStatus::*;
        for (status, finished, settled) in [
            (Queued, None, None),
            (Running, None, None),
            (NeedsDecision, None, None),
            (NeedsApproval, None, None),
            (Testing, None, None),
            (Shipping, None, None),
            (ReadyToShip, some("finished"), None),
            (Completed, some("finished"), None),
            (Paused, some("stopped"), None),
            (Failed, some("failed"), None),
            (Cancelled, some("cancelled"), some("cancelled")),
        ] {
            assert_eq!(done(status, Finished, false, false), finished, "{status:?}");
            assert_eq!(done(status, Settled, false, false), settled, "{status:?}");
        }
        assert_eq!(done(Completed, Settled, true, true), some("merged"));
        assert_eq!(done(Completed, Settled, true, false), some("merged"));
        assert_eq!(done(Completed, Settled, false, true), some("closed"));
    }

    #[test]
    fn adding_is_all_or_nothing() {
        let t = test_db();
        let (a, b, c, d) = (t.thread("A"), t.thread("B"), t.thread("C"), t.thread("D"));
        add_waits(&t.db, &a, std::slice::from_ref(&b), Settled).unwrap();
        add_waits(&t.db, &b, std::slice::from_ref(&c), Finished).unwrap();

        assert!(add_waits(&t.db, &a, std::slice::from_ref(&a), Settled).is_err());
        let err = add_waits(&t.db, &c, &[d.clone(), a.clone()], Settled).unwrap_err();
        assert_eq!(err, "“A” is already waiting for “C”");
        t.status(&b, OrchTaskStatus::Cancelled);
        let err = add_waits(&t.db, &c, &[d.clone(), b.clone()], Settled).unwrap_err();
        assert!(err.starts_with("“B” is already cancelled"), "{err}");
        assert!(t.outcomes(&c, Settled).is_empty());

        // A released wait no longer makes a loop.
        assert_eq!(mark_done(&t.db, &b, Settled).unwrap(), std::slice::from_ref(&a));
        add_waits(&t.db, &c, std::slice::from_ref(&a), Settled).unwrap();
    }

    #[test]
    fn the_last_release_is_reported_once() {
        let t = test_db();
        let (waiting, a, b) = (t.thread("Waiting"), t.thread("A"), t.thread("B"));
        add_waits(&t.db, &waiting, &[a.clone(), b.clone()], Settled).unwrap();
        delete_task(&t.db, &a).unwrap();
        assert!(mark_done(&t.db, &a, Settled).unwrap().is_empty());
        assert!(remove_waits(&t.db, &waiting, Some(&b), Settled).unwrap());
        assert!(!remove_waits(&t.db, &waiting, Some(&b), Settled).unwrap());
        assert_eq!(
            t.outcomes(&waiting, Settled),
            [
                ("A".into(), some("discarded")),
                ("B".into(), some("removed"))
            ]
        );
        assert!(open_waits(&t.db, Settled).unwrap().is_empty());

        add_waits(&t.db, &waiting, std::slice::from_ref(&b), Settled).unwrap();
        assert_eq!(waits_on(&t.db, &b, Settled).unwrap().len(), 1);
        clear_released(&t.db, &waiting, Settled).unwrap();
        assert_eq!(t.outcomes(&waiting, Settled), [("B".into(), None)]);
        delete_task(&t.db, &waiting).unwrap();
        assert!(open_waits(&t.db, Settled).unwrap().is_empty());
    }

    #[test]
    fn waits_released_together_need_every_thread_done_at_once() {
        let t = test_db();
        let (parent, a, b) = (t.thread("Parent"), t.thread("A"), t.thread("B"));
        add_waits(&t.db, &parent, &[a.clone(), b.clone()], Finished).unwrap();
        t.status(&a, OrchTaskStatus::Failed);
        assert!(!release_if_all_done(&t.db, &parent, Finished).unwrap());
        t.status(&a, OrchTaskStatus::Running);
        t.status(&b, OrchTaskStatus::Completed);
        assert!(!release_if_all_done(&t.db, &parent, Finished).unwrap());
        assert_eq!(open_waits(&t.db, Finished).unwrap().len(), 2);

        delete_task(&t.db, &a).unwrap();
        assert!(!release_if_all_done(&t.db, &parent, Settled).unwrap());
        assert!(release_if_all_done(&t.db, &parent, Finished).unwrap());
        assert!(!release_if_all_done(&t.db, &parent, Finished).unwrap());
        assert_eq!(
            t.outcomes(&parent, Finished),
            [
                ("A".into(), some("discarded")),
                ("B".into(), some("finished"))
            ]
        );
    }
}
