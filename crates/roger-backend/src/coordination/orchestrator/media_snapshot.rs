//! Agents publish files by path, usually inside a worktree or `/tmp` that is later removed. A copy
//! under the app data dir keeps the artifact viewable after that.

use std::path::{Path, PathBuf};

use super::routes::{
    local_artifact_file_path, resolve_safe_artifact_file_path, MAX_ARTIFACT_DOWNLOAD_BYTES,
};
use super::store;
use super::types::{OrchArtifact, OrchTask};
use crate::db::Database;
use crate::workspace::markdown_files;

fn copy_path(db: &Database, artifact_id: &str, registered: &str) -> Option<PathBuf> {
    let normalized = local_artifact_file_path(registered)?;
    let name = Path::new(&normalized).file_name()?;
    Some(db.artifact_media_dir.join(artifact_id).join(name))
}

pub fn existing(db: &Database, artifact: &OrchArtifact) -> Option<PathBuf> {
    copy_path(db, &artifact.id, artifact.path.as_deref()?).filter(|p| p.is_file())
}

/// Once a worktree is gone, a relative path finds the main checkout's version of the file, which may
/// not be the one the thread published.
pub fn outlives_worktree(task: &OrchTask, registered: &str) -> bool {
    let worktree = task.worktree_path.as_deref().map(str::trim).unwrap_or_default();
    let Some(normalized) = local_artifact_file_path(registered) else {
        return false;
    };
    Path::new(&normalized).is_relative()
        && !worktree.is_empty()
        && !Path::new(worktree).is_dir()
}

/// Does nothing when there is no file to read, leaving any earlier copy in place.
pub fn capture(db: &Database, artifact: &OrchArtifact) -> Result<(), String> {
    let Some(registered) = artifact.path.as_deref() else {
        return Ok(());
    };
    let Some(normalized) = local_artifact_file_path(registered) else {
        return Ok(());
    };
    let Some(target) = copy_path(db, &artifact.id, &normalized) else {
        return Ok(());
    };
    let base = if Path::new(&normalized).is_absolute() {
        db.artifact_media_dir.clone()
    } else {
        let Some(task) = store::get_task(db, &artifact.task_id)? else {
            return Ok(());
        };
        if outlives_worktree(&task, &normalized) && existing(db, artifact).is_some() {
            return Ok(());
        }
        match task_dir(db, &task)? {
            Some(dir) => dir,
            None => return Ok(()),
        }
    };
    let Ok((source, _)) = resolve_safe_artifact_file_path(&base, &normalized) else {
        return Ok(());
    };
    // The resolver only checks this for files outside the thread's folder.
    if markdown_files::is_sensitive_file_path(&source) {
        return Ok(());
    }
    let size = std::fs::metadata(&source)
        .map_err(|e| format!("stat {}: {e}", source.display()))?
        .len();
    if size > MAX_ARTIFACT_DOWNLOAD_BYTES {
        return Ok(());
    }

    let dir = db.artifact_media_dir.join(&artifact.id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let partial = dir.join(".partial");
    std::fs::copy(&source, &partial).map_err(|e| format!("copy {}: {e}", source.display()))?;
    std::fs::rename(&partial, &target).map_err(|e| format!("rename to {}: {e}", target.display()))
}

/// The copy is a safety net, so failing to take it must not fail the publish.
pub fn capture_or_warn(db: &Database, artifact: &OrchArtifact) {
    if let Err(e) = capture(db, artifact) {
        eprintln!(
            "[orchestrator] could not keep a copy of artifact {}: {e}",
            artifact.id
        );
    }
}

/// Covers artifacts published before copies were taken, while their files still exist.
pub fn backfill(db: &Database) {
    match store::list_artifacts(db, None) {
        Ok(artifacts) => {
            for artifact in artifacts.iter().filter(|a| existing(db, a).is_none()) {
                capture_or_warn(db, artifact);
            }
        }
        Err(e) => eprintln!("[orchestrator] could not list artifacts to copy: {e}"),
    }
}

pub fn backfill_once(db: &Database) {
    const KEY: &str = "migration_media_snapshot_backfill_v1";
    let already_ran = db
        .with_conn(|conn| {
            use rusqlite::OptionalExtension;
            conn.query_row(
                "SELECT 1 FROM settings WHERE key = ?1",
                rusqlite::params![KEY],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .ok()
        .flatten()
        .is_some();
    if already_ran {
        return;
    }
    backfill(db);
    let _ = db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json) VALUES (?1, 'true')",
            rusqlite::params![KEY],
        )
        .map_err(|e| e.to_string())
    });
}

/// Agents keep editing files after publishing them, so the copies are renewed just before the
/// thread's worktree is removed.
pub fn refresh(db: &Database, task_id: &str) {
    match store::list_artifacts(db, Some(task_id)) {
        Ok(artifacts) => artifacts.iter().for_each(|a| capture_or_warn(db, a)),
        Err(e) => eprintln!("[orchestrator] could not list artifacts of {task_id} to copy: {e}"),
    }
}

pub fn remove(db: &Database, artifact_id: &str) {
    let dir = db.artifact_media_dir.join(artifact_id);
    match std::fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            eprintln!("[orchestrator] could not remove {}: {e}", dir.display());
        }
        _ => {}
    }
}

fn task_dir(db: &Database, task: &OrchTask) -> Result<Option<PathBuf>, String> {
    let project_path = match task.project_id.as_deref() {
        Some(id) => db.get_project(id)?.map(|p| p.path),
        None => None,
    };
    Ok([task.worktree_path.clone(), project_path]
        .into_iter()
        .flatten()
        .map(|p| PathBuf::from(p.trim()))
        .find(|p| p.is_dir()))
}
