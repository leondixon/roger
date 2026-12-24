use crate::db::Database;
use crate::workspace::git_diff;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrphanWorktreeEntry {
    pub path: String,
    pub project_dir: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrphanWorktreeReport {
    pub worktrees_dir: String,
    pub referenced_count: usize,
    pub orphans: Vec<OrphanWorktreeEntry>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PruneOrphanWorktreesReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
    pub remaining_orphans: usize,
}

fn collect_referenced_worktrees(db: &Database) -> Result<HashSet<PathBuf>, String> {
    let mut raw_paths: Vec<String> = Vec::new();
    db.with_conn(|conn| {
        for sql in [
            "SELECT worktree_path FROM orch_tasks WHERE worktree_path IS NOT NULL AND trim(worktree_path) != ''",
            "SELECT worktree_path FROM chats WHERE worktree_path IS NOT NULL AND trim(worktree_path) != ''",
        ] {
            let mut stmt = conn
                .prepare(sql)
                .map_err(|e| format!("prepare worktree ref query: {e}"))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| format!("query worktree refs: {e}"))?;
            for row in rows {
                let value = row.map_err(|e| format!("read worktree ref: {e}"))?;
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    raw_paths.push(trimmed.to_string());
                }
            }
        }
        Ok(())
    })?;

    let mut refs = HashSet::new();
    for raw in raw_paths {
        let p = PathBuf::from(&raw);
        if let Ok(canon) = std::fs::canonicalize(&p) {
            refs.insert(canon);
        }
        refs.insert(p);
    }
    Ok(refs)
}

fn is_referenced(path: &Path, refs: &HashSet<PathBuf>) -> bool {
    if refs.contains(path) {
        return true;
    }
    std::fs::canonicalize(path)
        .ok()
        .is_some_and(|canon| refs.contains(&canon))
}

fn sanitize_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}

pub fn find_orphan_worktrees(db: &Database) -> Result<OrphanWorktreeReport, String> {
    let refs = collect_referenced_worktrees(db)?;
    let root = &db.worktrees_dir;
    let mut orphans = Vec::new();

    if root.is_dir() {
        let project_entries =
            std::fs::read_dir(root).map_err(|e| format!("read worktrees dir: {e}"))?;
        for project_entry in project_entries.flatten() {
            let project_path = project_entry.path();
            if !project_path.is_dir() {
                continue;
            }
            let project_dir = project_entry.file_name().to_string_lossy().to_string();
            if project_path.join(".git").exists() {
                if !is_referenced(&project_path, &refs) {
                    orphans.push(OrphanWorktreeEntry {
                        path: project_path.to_string_lossy().to_string(),
                        project_dir: String::new(),
                        name: project_dir,
                    });
                }
                continue;
            }
            let Ok(wt_entries) = std::fs::read_dir(&project_path) else {
                continue;
            };
            for wt_entry in wt_entries.flatten() {
                let wt_path = wt_entry.path();
                if !wt_path.is_dir() {
                    continue;
                }
                if !is_referenced(&wt_path, &refs) {
                    orphans.push(OrphanWorktreeEntry {
                        path: wt_path.to_string_lossy().to_string(),
                        project_dir: project_dir.clone(),
                        name: wt_entry.file_name().to_string_lossy().to_string(),
                    });
                }
            }
        }
    }

    orphans.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(OrphanWorktreeReport {
        worktrees_dir: root.to_string_lossy().to_string(),
        referenced_count: refs.len(),
        orphans,
    })
}

pub fn spawn_sweeper(_state: crate::http::AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async {})
}

pub async fn prune_orphan_worktrees(db: &Database) -> Result<PruneOrphanWorktreesReport, String> {
    let report = find_orphan_worktrees(db)?;
    let mut repo_by_slug: HashMap<String, PathBuf> = HashMap::new();
    if let Ok(projects) = db.list_projects() {
        for proj in projects {
            let trimmed = proj.path.trim();
            if trimmed.is_empty() {
                continue;
            }
            let repo_path = PathBuf::from(trimmed);
            if repo_path.is_dir() {
                repo_by_slug.insert(sanitize_slug(&proj.name), repo_path.clone());
                repo_by_slug.insert(proj.name.to_ascii_lowercase(), repo_path);
            }
        }
    }

    let mut removed = Vec::new();
    let mut failed = Vec::new();
    let empty_repo = PathBuf::new();

    for entry in &report.orphans {
        let wt_path = PathBuf::from(&entry.path);
        let repo_dir = repo_by_slug
            .get(&entry.project_dir.to_ascii_lowercase())
            .or_else(|| repo_by_slug.get(&sanitize_slug(&entry.project_dir)))
            .unwrap_or(&empty_repo);
        match git_diff::remove_git_worktree(repo_dir, &db.worktrees_dir, &wt_path, None).await {
            Ok(()) => removed.push(entry.path.clone()),
            Err(e) => failed.push(format!("{}: {e}", entry.path)),
        }
    }

    if db.worktrees_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&db.worktrees_dir) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if dir.is_dir()
                    && std::fs::read_dir(&dir)
                        .ok()
                        .is_some_and(|mut it| it.next().is_none())
                {
                    let _ = std::fs::remove_dir(&dir);
                }
            }
        }
    }

    let remaining_orphans = find_orphan_worktrees(db)?.orphans.len();
    Ok(PruneOrphanWorktreesReport {
        removed,
        failed,
        remaining_orphans,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams};
    use crate::models::CreateChatReq;
    use uuid::Uuid;

    #[tokio::test]
    async fn orphan_worktree_audit_and_prune_preserves_task_and_chat_refs() {
        let tmp = std::env::temp_dir().join(format!("roger-wt-gc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        db.with_conn(store::init_orchestrator_tables).unwrap();

        let proj_wt_root = db.worktrees_dir.join("roger");
        let task_wt = proj_wt_root.join("active-task-wt");
        let chat_wt = proj_wt_root.join("active-chat-wt");
        let orphan_wt = proj_wt_root.join("orphan-task-wt");
        std::fs::create_dir_all(&task_wt).unwrap();
        std::fs::create_dir_all(&chat_wt).unwrap();
        std::fs::create_dir_all(&orphan_wt).unwrap();

        store::create_task(
            &db,
            CreateOrchTaskParams {
                title: "Active thread".to_string(),
                goal: "Keep worktree".to_string(),
                worktree_path: Some(task_wt.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        db.create_chat(CreateChatReq {
            title: Some("Active chat".to_string()),
            agent_id: Some("claude".to_string()),
            model: Some("opus-high".to_string()),
            project_id: None,
            branch: None,
            worktree_path: Some(chat_wt.to_string_lossy().to_string()),
        })
        .unwrap();

        let report = find_orphan_worktrees(&db).unwrap();
        assert_eq!(report.orphans.len(), 1);
        assert_eq!(report.orphans[0].name, "orphan-task-wt");

        let pruned = prune_orphan_worktrees(&db).await.unwrap();
        assert_eq!(pruned.removed.len(), 1);
        assert!(pruned.failed.is_empty());
        assert_eq!(pruned.remaining_orphans, 0);
        assert!(task_wt.is_dir());
        assert!(chat_wt.is_dir());
        assert!(!orphan_wt.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
