use crate::Database;
use rusqlite::{params, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseHealthStatus {
    Passed,
    Failed,
    BuildFailed,
}

impl BaseHealthStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::BuildFailed => "build_failed",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "passed" => Ok(Self::Passed),
            "failed" => Ok(Self::Failed),
            "build_failed" => Ok(Self::BuildFailed),
            other => Err(format!("unknown base health status: {other}")),
        }
    }

    pub fn is_broken(self) -> bool {
        !matches!(self, Self::Passed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseHealthRecord {
    pub repo_key: String,
    pub base_branch: String,
    pub base_sha: String,
    pub crate_name: String,
    pub status: BaseHealthStatus,
    pub failed_tests: Vec<String>,
    pub fix_task_id: Option<String>,
    pub checked_at: String,
}

fn row_to_record(row: &Row<'_>) -> rusqlite::Result<BaseHealthRecord> {
    let status_raw: String = row.get(4)?;
    let status = BaseHealthStatus::parse(&status_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        )
    })?;
    let failed_json: String = row.get(5)?;
    let failed_tests: Vec<String> = serde_json::from_str(&failed_json).unwrap_or_default();
    Ok(BaseHealthRecord {
        repo_key: row.get(0)?,
        base_branch: row.get(1)?,
        base_sha: row.get(2)?,
        crate_name: row.get(3)?,
        status,
        failed_tests,
        fix_task_id: row.get(6)?,
        checked_at: row.get(7)?,
    })
}

impl Database {
    pub fn get_base_health(
        &self,
        repo_key: &str,
        base_branch: &str,
        base_sha: &str,
        crates: &[String],
    ) -> Result<Vec<BaseHealthRecord>, String> {
        if crates.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT repo_key, base_branch, base_sha, crate_name, status,
                            failed_tests_json, fix_task_id, checked_at
                     FROM repo_base_health
                     WHERE repo_key = ?1 AND base_branch = ?2 AND base_sha = ?3",
                )
                .map_err(|e| format!("prepare get_base_health: {e}"))?;
            let rows = stmt
                .query_map(params![repo_key, base_branch, base_sha], row_to_record)
                .map_err(|e| format!("query get_base_health: {e}"))?;
            let mut out = Vec::new();
            for row in rows {
                let rec = row.map_err(|e| format!("read base_health row: {e}"))?;
                if crates.iter().any(|c| c == &rec.crate_name) {
                    out.push(rec);
                }
            }
            Ok(out)
        })
    }

    pub fn list_broken_base_health(
        &self,
        repo_key: &str,
        base_branch: &str,
        base_sha: &str,
    ) -> Result<Vec<BaseHealthRecord>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT repo_key, base_branch, base_sha, crate_name, status,
                            failed_tests_json, fix_task_id, checked_at
                     FROM repo_base_health
                     WHERE repo_key = ?1 AND base_branch = ?2 AND base_sha = ?3
                       AND status != 'passed'
                     ORDER BY crate_name ASC",
                )
                .map_err(|e| format!("prepare list_broken_base_health: {e}"))?;
            let rows = stmt
                .query_map(params![repo_key, base_branch, base_sha], row_to_record)
                .map_err(|e| format!("query list_broken_base_health: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("read broken base_health: {e}"))
        })
    }

    pub fn upsert_base_health(&self, records: &[BaseHealthRecord]) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "INSERT INTO repo_base_health (
                        repo_key, base_branch, base_sha, crate_name, status,
                        failed_tests_json, fix_task_id, checked_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(repo_key, base_branch, base_sha, crate_name) DO UPDATE SET
                        status = excluded.status,
                        failed_tests_json = excluded.failed_tests_json,
                        fix_task_id = COALESCE(excluded.fix_task_id, repo_base_health.fix_task_id),
                        checked_at = excluded.checked_at",
                )
                .map_err(|e| format!("prepare upsert_base_health: {e}"))?;
            for rec in records {
                let failed_json = serde_json::to_string(&rec.failed_tests)
                    .map_err(|e| format!("serialize failed_tests: {e}"))?;
                stmt.execute(params![
                    rec.repo_key,
                    rec.base_branch,
                    rec.base_sha,
                    rec.crate_name,
                    rec.status.as_str(),
                    failed_json,
                    rec.fix_task_id,
                    rec.checked_at,
                ])
                .map_err(|e| format!("upsert base_health {}: {e}", rec.crate_name))?;
            }
            Ok(())
        })
    }

    pub fn set_base_health_fix_task(
        &self,
        repo_key: &str,
        base_branch: &str,
        base_sha: &str,
        fix_task_id: &str,
    ) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE repo_base_health
                 SET fix_task_id = ?4
                 WHERE repo_key = ?1 AND base_branch = ?2 AND base_sha = ?3
                   AND status != 'passed'",
                params![repo_key, base_branch, base_sha, fix_task_id],
            )
            .map_err(|e| format!("set_base_health_fix_task: {e}"))?;
            Ok(())
        })
    }

    pub fn prune_old_base_health(
        &self,
        repo_key: &str,
        base_branch: &str,
        keep_sha: &str,
    ) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM repo_base_health
                 WHERE repo_key = ?1 AND base_branch = ?2 AND base_sha != ?3",
                params![repo_key, base_branch, keep_sha],
            )
            .map_err(|e| format!("prune_old_base_health: {e}"))?;
            Ok(())
        })
    }
}
