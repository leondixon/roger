//! `sandbox.json`, which says who a sandbox folder belongs to, and clearing up the folders that a
//! live backend which did not shut down cleanly left behind.

use super::sweep::kill_processes_in;
use crate::runtime::process_tree;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const RECORD_FILE: &str = "sandbox.json";

/// The start times tell a process apart from a later one that reused its pid.
#[derive(Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub artifact_id: String,
    pub pid: Option<u32>,
    pub started: Option<String>,
    pub owner_pid: u32,
    pub owner_started: String,
}

impl Record {
    pub fn write(&self, root: &Path) -> Result<(), String> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(root.join(RECORD_FILE))
            .and_then(|mut file| file.write_all(&text))
            .map_err(|e| format!("Could not write {RECORD_FILE} in {}: {e}", root.display()))
    }

    /// `None` unless `root` is a real folder holding our record under its own name. Symlinks are
    /// never followed, so nothing outside the folder can be mistaken for a sandbox.
    fn read(root: &Path) -> Option<Self> {
        let file = root.join(RECORD_FILE);
        if !fs::symlink_metadata(root).ok()?.is_dir()
            || !fs::symlink_metadata(&file).ok()?.is_file()
        {
            return None;
        }
        let record: Self = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        (root.file_name()?.to_str() == Some(record.id.as_str())).then_some(record)
    }
}

/// Removes a sandbox folder. Links inside it, such as the one to the keychains, are removed
/// without touching what they point at.
pub fn delete_root(root: &Path) {
    if let Err(e) = fs::remove_dir_all(root) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[sandbox] could not delete {}: {e}", root.display());
        }
    }
}

pub async fn clear_leftovers(roots: &Path) {
    let entries = match fs::read_dir(roots) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[sandbox] could not list {}: {e}", roots.display());
            }
            return;
        }
    };
    for entry in entries.flatten() {
        let root = entry.path();
        let Some(record) = Record::read(&root) else {
            continue;
        };
        // Another live backend (or this one) is still looking after it.
        if process_tree::start_time(record.owner_pid).await.as_ref() == Some(&record.owner_started)
        {
            continue;
        }
        if let (Some(pid), Some(started)) = (record.pid, record.started.as_deref()) {
            process_tree::snapshot_tree(pid, started)
                .await
                .terminate()
                .await;
        }
        // Even when the recorded process has died: what it started may have outlived it.
        kill_processes_in(&root).await;
        delete_root(&root);
    }
}
