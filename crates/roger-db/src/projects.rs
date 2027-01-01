use super::{is_unique_constraint_error, Database};
use roger_backend_models::models::{CreateProjectReq, Project, UpdateProjectReq, WorkspaceRepo};
use roger_backend_models::ticket_prefix::{generate_ticket_prefix, normalize_ticket_prefix, validate_ticket_prefix};
use roger_workspace::github::{canonical_https_url, parse_github_repo, repo_id_for_github, repo_id_for_local};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::fmt;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectWriteError {
    Invalid(String),
    Conflict(String),
    Db(String),
}

impl fmt::Display for ProjectWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::Conflict(msg) | Self::Db(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ProjectWriteError {}

impl From<ProjectWriteError> for String {
    fn from(err: ProjectWriteError) -> Self {
        err.to_string()
    }
}

fn normalize_string_list(items: Vec<String>, uppercase: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in items {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val = if uppercase {
            trimmed.to_ascii_uppercase()
        } else {
            trimmed.to_string()
        };
        if !out.iter().any(|existing| existing == &val) {
            out.push(val);
        }
    }
    out
}

fn without_key(raw: Option<String>, key: &str) -> Result<Option<String>, String> {
    let mut keys: Vec<String> = serde_json::from_str(&raw.unwrap_or_default()).unwrap_or_default();
    let before = keys.len();
    keys.retain(|existing| existing != key);
    if keys.len() == before {
        return Ok(None);
    }
    serde_json::to_string(&keys)
        .map(Some)
        .map_err(|e| e.to_string())
}

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            path TEXT NOT NULL,
            color TEXT NOT NULL DEFAULT '#1884fc',
            ticket_prefix TEXT NOT NULL DEFAULT '',
            default_branch TEXT,
            default_use_worktree INTEGER NOT NULL DEFAULT 1,
            auto_push_on_merge INTEGER NOT NULL DEFAULT 1,
            auto_merge_base INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS workspace_repos (
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            repo_id TEXT NOT NULL,
            github_repo TEXT,
            remote_url TEXT,
            default_branch TEXT,
            is_main INTEGER NOT NULL DEFAULT 0,
            position INTEGER NOT NULL DEFAULT 0,
            path TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (project_id, repo_id)
        );

        CREATE INDEX IF NOT EXISTS idx_workspace_repos_github
            ON workspace_repos(lower(github_repo));
        ",
    )
    .map_err(|e| format!("init schema: {e}"))
}

pub(super) fn ensure_columns(conn: &Connection) -> Result<(), String> {
    Database::ensure_columns(
        conn,
        "projects",
        &[
            ("default_branch", "TEXT"),
            ("default_use_worktree", "INTEGER NOT NULL DEFAULT 1"),
            ("auto_push_on_merge", "INTEGER NOT NULL DEFAULT 1"),
            ("auto_merge_base", "INTEGER NOT NULL DEFAULT 1"),
            ("linear_team_keys_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("linear_project_ids_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("ticket_prefix", "TEXT NOT NULL DEFAULT ''"),
            ("run_commands_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("default_node_id", "TEXT"),
            ("vault_secret_keys_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("vault_project_id", "TEXT"),
        ],
    )?;
    backfill_workspace_repos(conn)
}

fn backfill_workspace_repos(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "INSERT INTO workspace_repos (project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path)
         SELECT p.id, 'local-' || p.id, NULL, NULL, p.default_branch, 1, 0, COALESCE(p.path, '')
         FROM projects p
         WHERE NOT EXISTS (SELECT 1 FROM workspace_repos r WHERE r.project_id = p.id)",
        [],
    )
    .map_err(|e| format!("backfill workspace_repos: {e}"))?;
    Ok(())
}

fn map_workspace_repo_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRepo> {
    Ok(WorkspaceRepo {
        project_id: r.get(0)?,
        repo_id: r.get(1)?,
        github_repo: r.get(2)?,
        remote_url: r.get(3)?,
        default_branch: r.get(4)?,
        is_main: r.get::<_, i64>(5).unwrap_or(0) != 0,
        position: r.get::<_, i32>(6).unwrap_or(0),
        path: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
    })
}

fn load_repos_for_project(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<WorkspaceRepo>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path
             FROM workspace_repos
             WHERE project_id = ?1
             ORDER BY is_main DESC, position ASC, repo_id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![project_id], map_workspace_repo_row)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

fn attach_main_repo_fields(project: &mut Project, repos: Vec<WorkspaceRepo>) {
    if let Some(main) = repos.iter().find(|r| r.is_main).or_else(|| repos.first()) {
        project.path = main.path.clone();
        project.default_branch = main.default_branch.clone();
    }
    project.repos = repos;
}

impl Database {
    fn map_project_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
        let team_keys_raw: String = r.get::<_, Option<String>>(10)?.unwrap_or_default();
        let proj_ids_raw: String = r.get::<_, Option<String>>(11)?.unwrap_or_default();
        let run_cmds_raw: String = r.get::<_, Option<String>>(13)?.unwrap_or_default();
        let vault_keys_raw: String = r.get::<_, Option<String>>(15)?.unwrap_or_default();
        Ok(Project {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            path: r.get(3)?,
            color: r.get(4)?,
            default_branch: r.get(5)?,
            default_use_worktree: r.get::<_, i64>(6).unwrap_or(1) != 0,
            auto_push_on_merge: r.get::<_, i64>(7).unwrap_or(1) != 0,
            auto_merge_base: r.get::<_, i64>(17).unwrap_or(1) != 0,
            linear_team_keys: serde_json::from_str(&team_keys_raw).unwrap_or_default(),
            linear_project_ids: serde_json::from_str(&proj_ids_raw).unwrap_or_default(),
            run_commands: serde_json::from_str(&run_cmds_raw).unwrap_or_default(),
            default_node_id: r.get(14)?,
            repos: Vec::new(),
            vault_secret_keys: serde_json::from_str(&vault_keys_raw).unwrap_or_default(),
            vault_project_id: r.get(16)?,
            created_at: r.get(8)?,
            updated_at: r.get(9)?,
            ticket_prefix: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
        })
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id, auto_merge_base
                 FROM projects ORDER BY name COLLATE NOCASE ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_project_row)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        let mut repos_by_project: HashMap<String, Vec<WorkspaceRepo>> = HashMap::new();
        let mut repo_stmt = conn
            .prepare(
                "SELECT project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path
                 FROM workspace_repos
                 ORDER BY is_main DESC, position ASC, repo_id ASC",
            )
            .map_err(|e| e.to_string())?;
        let repo_rows = repo_stmt
            .query_map([], map_workspace_repo_row)
            .map_err(|e| e.to_string())?;
        for row in repo_rows {
            let repo = row.map_err(|e| e.to_string())?;
            repos_by_project
                .entry(repo.project_id.clone())
                .or_default()
                .push(repo);
        }
        for proj in &mut out {
            let repos = repos_by_project.remove(&proj.id).unwrap_or_default();
            attach_main_repo_fields(proj, repos);
        }
        Ok(out)
    }

    pub fn get_project(&self, id: &str) -> Result<Option<Project>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let Some(mut proj) = conn
            .query_row(
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id, auto_merge_base
                 FROM projects WHERE id = ?1",
                params![id],
                Self::map_project_row,
            )
            .optional()
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let repos = load_repos_for_project(&conn, &proj.id)?;
        attach_main_repo_fields(&mut proj, repos);
        Ok(Some(proj))
    }

    pub fn create_project(&self, req: CreateProjectReq) -> Result<Project, ProjectWriteError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(ProjectWriteError::Invalid(
                "Project name is required".to_string(),
            ));
        }
        let id = format!("proj-{}", Uuid::new_v4());
        let now = Utc::now().to_rfc3339();
        let path = req.path.unwrap_or_default().trim().to_string();
        let color = if req.color.trim().is_empty() {
            "#1884fc".to_string()
        } else {
            req.color.trim().to_string()
        };
        let description = req.description.trim().to_string();
        let default_use_worktree = req.default_use_worktree.unwrap_or(true);
        let auto_push_on_merge = req.auto_push_on_merge.unwrap_or(true);
        let auto_merge_base = req.auto_merge_base.unwrap_or(true);
        let linear_team_keys = normalize_string_list(req.linear_team_keys.unwrap_or_default(), true);
        let linear_project_ids =
            normalize_string_list(req.linear_project_ids.unwrap_or_default(), false);
        let run_commands = roger_backend_models::models::sanitize_run_commands(req.run_commands.unwrap_or_default());
        let team_keys_json =
            serde_json::to_string(&linear_team_keys).unwrap_or_else(|_| "[]".into());
        let proj_ids_json =
            serde_json::to_string(&linear_project_ids).unwrap_or_else(|_| "[]".into());
        let run_cmds_json =
            serde_json::to_string(&run_commands).unwrap_or_else(|_| "[]".into());

        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;

        let mut used = HashSet::new();
        let mut avoid_linear = HashSet::new();
        let mut prefix_owners: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT name, ticket_prefix, linear_team_keys_json FROM projects")
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    ))
                })
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            for row in rows {
                let (existing_name, existing_prefix, keys_raw) =
                    row.map_err(|e| ProjectWriteError::Db(e.to_string()))?;
                let normalized = normalize_ticket_prefix(&existing_prefix);
                if !normalized.is_empty() {
                    used.insert(normalized.clone());
                    prefix_owners.push((normalized, existing_name));
                }
                let keys: Vec<String> = serde_json::from_str(&keys_raw).unwrap_or_default();
                for key in keys {
                    let k = normalize_ticket_prefix(&key);
                    if !k.is_empty() {
                        avoid_linear.insert(k);
                    }
                }
            }
        }
        for key in &linear_team_keys {
            let k = normalize_ticket_prefix(key);
            if !k.is_empty() {
                avoid_linear.insert(k);
            }
        }

        let ticket_prefix = match req.ticket_prefix.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() => {
                let validated =
                    validate_ticket_prefix(raw).map_err(ProjectWriteError::Invalid)?;
                if let Some((_, owner_name)) =
                    prefix_owners.iter().find(|(p, _)| p == &validated)
                {
                    return Err(ProjectWriteError::Conflict(format!(
                        "Ticket prefix '{validated}' is already used by project '{owner_name}'"
                    )));
                }
                validated
            }
            _ => generate_ticket_prefix(name, &used, &avoid_linear),
        };

        let default_node_id = req
            .default_node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let vault_secret_keys =
            normalize_string_list(req.vault_secret_keys.unwrap_or_default(), false);
        let vault_keys_json =
            serde_json::to_string(&vault_secret_keys).unwrap_or_else(|_| "[]".into());
        let vault_project_id = req
            .vault_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let github_repo = match req.github.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(parse_github_repo(raw).ok_or_else(|| {
                ProjectWriteError::Invalid(format!("Invalid GitHub repository '{raw}'"))
            })?),
            None => None,
        };
        let remote_url = github_repo.as_deref().map(canonical_https_url);
        let main_repo_id = match github_repo.as_deref() {
            Some(gh) => repo_id_for_github(gh),
            None => repo_id_for_local(&id),
        };

        conn.execute(
            "INSERT INTO projects (id, name, description, path, color, ticket_prefix, default_branch, default_use_worktree, auto_push_on_merge, auto_merge_base, linear_team_keys_json, linear_project_ids_json, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
            params![
                id,
                name,
                description,
                path,
                color,
                ticket_prefix,
                if default_use_worktree { 1 } else { 0 },
                if auto_push_on_merge { 1 } else { 0 },
                if auto_merge_base { 1 } else { 0 },
                team_keys_json,
                proj_ids_json,
                run_cmds_json,
                default_node_id,
                vault_keys_json,
                vault_project_id,
                now
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{ticket_prefix}' is already in use"
                ))
            } else {
                ProjectWriteError::Db(e.to_string())
            }
        })?;

        conn.execute(
            "INSERT INTO workspace_repos (project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path)
             VALUES (?1, ?2, ?3, ?4, NULL, 1, 0, ?5)",
            params![id, main_repo_id, github_repo, remote_url, path],
        )
        .map_err(|e| ProjectWriteError::Db(e.to_string()))?;

        let main_repo = WorkspaceRepo {
            project_id: id.clone(),
            repo_id: main_repo_id,
            github_repo,
            remote_url,
            default_branch: None,
            is_main: true,
            position: 0,
            path: path.clone(),
        };

        Ok(Project {
            id,
            name: name.to_string(),
            description,
            path,
            color,
            ticket_prefix,
            default_branch: None,
            default_use_worktree,
            auto_push_on_merge,
            auto_merge_base,
            linear_team_keys,
            linear_project_ids,
            run_commands,
            default_node_id,
            repos: vec![main_repo],
            vault_secret_keys,
            vault_project_id,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_project(
        &self,
        id: &str,
        req: UpdateProjectReq,
    ) -> Result<Option<Project>, ProjectWriteError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let Some(mut proj) = conn
            .query_row(
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id, auto_merge_base
                 FROM projects WHERE id = ?1",
                params![id],
                Self::map_project_row,
            )
            .optional()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?
        else {
            return Ok(None);
        };

        if let Some(raw_prefix) = req.ticket_prefix {
            let validated =
                validate_ticket_prefix(&raw_prefix).map_err(ProjectWriteError::Invalid)?;
            let conflict: Option<String> = conn
                .query_row(
                    "SELECT name FROM projects WHERE ticket_prefix = ?1 AND id != ?2 LIMIT 1",
                    params![validated, proj.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            if let Some(owner_name) = conflict {
                return Err(ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{validated}' is already used by project '{owner_name}'"
                )));
            }
            proj.ticket_prefix = validated;
        }
        if let Some(name) = req.name {
            let n = name.trim();
            if !n.is_empty() {
                proj.name = n.to_string();
            }
        }
        if let Some(desc) = req.description {
            proj.description = desc.trim().to_string();
        }
        let path_changed = req.path.is_some();
        if let Some(path) = req.path {
            proj.path = path.trim().to_string();
        }
        if let Some(color) = req.color {
            let c = color.trim();
            if !c.is_empty() {
                proj.color = c.to_string();
            }
        }
        let default_branch_changed = req.default_branch.is_some();
        if let Some(default_branch) = req.default_branch {
            let b = default_branch.trim();
            proj.default_branch = if b.is_empty() {
                None
            } else {
                Some(b.to_string())
            };
        }
        if let Some(default_use_worktree) = req.default_use_worktree {
            proj.default_use_worktree = default_use_worktree;
        }
        if let Some(auto_push_on_merge) = req.auto_push_on_merge {
            proj.auto_push_on_merge = auto_push_on_merge;
        }
        if let Some(auto_merge_base) = req.auto_merge_base {
            proj.auto_merge_base = auto_merge_base;
        }
        if let Some(keys) = req.linear_team_keys {
            proj.linear_team_keys = normalize_string_list(keys, true);
        }
        if let Some(ids) = req.linear_project_ids {
            proj.linear_project_ids = normalize_string_list(ids, false);
        }
        if let Some(cmds) = req.run_commands {
            proj.run_commands = roger_backend_models::models::sanitize_run_commands(cmds);
        }
        if let Some(node) = req.default_node_id {
            let trimmed = node.trim();
            proj.default_node_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Some(keys) = req.vault_secret_keys {
            proj.vault_secret_keys = normalize_string_list(keys, false);
        }
        if let Some(vault_proj) = req.vault_project_id {
            let trimmed = vault_proj.trim();
            proj.vault_project_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        proj.updated_at = Utc::now().to_rfc3339();
        let team_keys_json =
            serde_json::to_string(&proj.linear_team_keys).unwrap_or_else(|_| "[]".into());
        let proj_ids_json =
            serde_json::to_string(&proj.linear_project_ids).unwrap_or_else(|_| "[]".into());
        let run_cmds_json =
            serde_json::to_string(&proj.run_commands).unwrap_or_else(|_| "[]".into());
        let vault_keys_json =
            serde_json::to_string(&proj.vault_secret_keys).unwrap_or_else(|_| "[]".into());

        conn.execute(
            "UPDATE projects SET name = ?1, description = ?2, path = ?3, color = ?4, ticket_prefix = ?5, default_branch = ?6, default_use_worktree = ?7, auto_push_on_merge = ?8, auto_merge_base = ?9, linear_team_keys_json = ?10, linear_project_ids_json = ?11, run_commands_json = ?12, default_node_id = ?13, vault_secret_keys_json = ?14, vault_project_id = ?15, updated_at = ?16 WHERE id = ?17",
            params![
                proj.name,
                proj.description,
                proj.path,
                proj.color,
                proj.ticket_prefix,
                proj.default_branch,
                if proj.default_use_worktree { 1 } else { 0 },
                if proj.auto_push_on_merge { 1 } else { 0 },
                if proj.auto_merge_base { 1 } else { 0 },
                team_keys_json,
                proj_ids_json,
                run_cmds_json,
                proj.default_node_id,
                vault_keys_json,
                proj.vault_project_id,
                proj.updated_at,
                proj.id
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                ProjectWriteError::Conflict(format!(
                    "Ticket prefix '{}' is already in use",
                    proj.ticket_prefix
                ))
            } else {
                ProjectWriteError::Db(e.to_string())
            }
        })?;
        if path_changed {
            conn.execute(
                "UPDATE workspace_repos SET path = ?1 WHERE project_id = ?2 AND is_main = 1",
                params![proj.path, proj.id],
            )
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        }
        if default_branch_changed {
            conn.execute(
                "UPDATE workspace_repos SET default_branch = ?1 WHERE project_id = ?2 AND is_main = 1",
                params![proj.default_branch, proj.id],
            )
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        }
        let repos = load_repos_for_project(&conn, &proj.id).map_err(ProjectWriteError::Db)?;
        attach_main_repo_fields(&mut proj, repos);
        Ok(Some(proj))
    }

    pub fn add_project_vault_key(
        &self,
        project_id: &str,
        key: &str,
        vault_project_id: Option<&str>,
    ) -> Result<bool, String> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            let found: Option<(Option<String>, Option<String>)> = tx
                .query_row(
                    "SELECT vault_secret_keys_json, vault_project_id FROM projects WHERE id = ?1",
                    params![project_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((raw, linked)) = found else {
                return Ok(false);
            };
            let mut keys: Vec<String> =
                serde_json::from_str(&raw.unwrap_or_default()).unwrap_or_default();
            if !keys.iter().any(|existing| existing == key) {
                keys.push(key.to_string());
            }
            let encoded = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE projects SET vault_secret_keys_json = ?2, vault_project_id = ?3, updated_at = ?4 WHERE id = ?1",
                params![
                    project_id,
                    encoded,
                    vault_project_id.map(str::to_string).or(linked),
                    Utc::now().to_rfc3339()
                ],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(true)
        })
    }

    pub fn remove_project_vault_key(&self, project_id: &str, key: &str) -> Result<bool, String> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            let found: Option<Option<String>> = tx
                .query_row(
                    "SELECT vault_secret_keys_json FROM projects WHERE id = ?1",
                    params![project_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some(project_keys) = found else {
                return Ok(false);
            };
            let now = Utc::now().to_rfc3339();
            if let Some(encoded) = without_key(project_keys, key)? {
                tx.execute(
                    "UPDATE projects SET vault_secret_keys_json = ?2, updated_at = ?3 WHERE id = ?1",
                    params![project_id, encoded, now],
                )
                .map_err(|e| e.to_string())?;
            }
            let threads: Vec<(String, Option<String>)> = tx
                .prepare("SELECT id, vault_secret_keys_json FROM orch_tasks WHERE project_id = ?1")
                .map_err(|e| e.to_string())?
                .query_map(params![project_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<_>>()
                .map_err(|e| e.to_string())?;
            for (task_id, task_keys) in threads {
                if let Some(encoded) = without_key(task_keys, key)? {
                    tx.execute(
                        "UPDATE orch_tasks SET vault_secret_keys_json = ?2, updated_at = ?3 WHERE id = ?1",
                        params![task_id, encoded, now],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(true)
        })
    }

    pub fn threads_outside_project_hold_vault_key(
        &self,
        project_id: Option<&str>,
        key: &str,
    ) -> Result<bool, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM orch_tasks, json_each(orch_tasks.vault_secret_keys_json) AS held
                 WHERE held.value = ?1 AND (?2 IS NULL OR orch_tasks.project_id IS NOT ?2))",
                params![key, project_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
        })
    }

    pub fn list_workspace_repos(&self, project_id: &str) -> Result<Vec<WorkspaceRepo>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        load_repos_for_project(&conn, project_id)
    }

    pub fn get_workspace_repo(
        &self,
        project_id: &str,
        repo_id: &str,
    ) -> Result<Option<WorkspaceRepo>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path
             FROM workspace_repos WHERE project_id = ?1 AND repo_id = ?2",
            params![project_id, repo_id],
            map_workspace_repo_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn add_workspace_repo(
        &self,
        project_id: &str,
        mut repo: WorkspaceRepo,
    ) -> Result<WorkspaceRepo, ProjectWriteError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1",
                params![project_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        if exists.is_none() {
            return Err(ProjectWriteError::Invalid("Workspace not found".to_string()));
        }
        let max_pos: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) FROM workspace_repos WHERE project_id = ?1",
                params![project_id],
                |r| r.get(0),
            )
            .unwrap_or(-1);
        repo.project_id = project_id.to_string();
        if repo.position <= max_pos {
            repo.position = max_pos + 1;
        }
        if repo.is_main {
            conn.execute(
                "UPDATE workspace_repos SET is_main = 0 WHERE project_id = ?1",
                params![project_id],
            )
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        }
        conn.execute(
            "INSERT INTO workspace_repos (project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                repo.project_id,
                repo.repo_id,
                repo.github_repo,
                repo.remote_url,
                repo.default_branch,
                if repo.is_main { 1 } else { 0 },
                repo.position,
                repo.path,
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                ProjectWriteError::Conflict("Repository is already in this workspace".to_string())
            } else {
                ProjectWriteError::Db(e.to_string())
            }
        })?;
        if repo.is_main {
            let _ = conn.execute(
                "UPDATE projects SET path = ?1, default_branch = ?2, updated_at = ?3 WHERE id = ?4",
                params![repo.path, repo.default_branch, Utc::now().to_rfc3339(), project_id],
            );
        }
        Ok(repo)
    }

    #[expect(clippy::too_many_arguments, reason = "explicit patch fields for workspace_repos")]
    pub fn update_workspace_repo(
        &self,
        project_id: &str,
        repo_id: &str,
        is_main: Option<bool>,
        path: Option<String>,
        default_branch: Option<Option<String>>,
        github_repo: Option<Option<String>>,
        remote_url: Option<Option<String>>,
    ) -> Result<Option<WorkspaceRepo>, ProjectWriteError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let Some(mut repo) = conn
            .query_row(
                "SELECT project_id, repo_id, github_repo, remote_url, default_branch, is_main, position, path
                 FROM workspace_repos WHERE project_id = ?1 AND repo_id = ?2",
                params![project_id, repo_id],
                map_workspace_repo_row,
            )
            .optional()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?
        else {
            return Ok(None);
        };
        if let Some(false) = is_main {
            if repo.is_main {
                return Err(ProjectWriteError::Invalid(
                    "Cannot unset main repo directly; set another repo as main instead".to_string(),
                ));
            }
        }
        if let Some(true) = is_main {
            conn.execute(
                "UPDATE workspace_repos SET is_main = 0 WHERE project_id = ?1",
                params![project_id],
            )
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
            repo.is_main = true;
        }
        if let Some(p) = path {
            repo.path = p.trim().to_string();
        }
        if let Some(b) = default_branch {
            repo.default_branch = b.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        }
        if let Some(gh) = github_repo {
            repo.github_repo = gh.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        }
        if let Some(url) = remote_url {
            repo.remote_url = url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        }
        conn.execute(
            "UPDATE workspace_repos SET github_repo = ?1, remote_url = ?2, default_branch = ?3, is_main = ?4, path = ?5
             WHERE project_id = ?6 AND repo_id = ?7",
            params![
                repo.github_repo,
                repo.remote_url,
                repo.default_branch,
                if repo.is_main { 1 } else { 0 },
                repo.path,
                project_id,
                repo_id,
            ],
        )
        .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        if repo.is_main {
            let _ = conn.execute(
                "UPDATE projects SET path = ?1, default_branch = ?2, updated_at = ?3 WHERE id = ?4",
                params![repo.path, repo.default_branch, Utc::now().to_rfc3339(), project_id],
            );
        }
        Ok(Some(repo))
    }

    pub fn delete_workspace_repo(
        &self,
        project_id: &str,
        repo_id: &str,
    ) -> Result<bool, ProjectWriteError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let is_main: Option<i64> = conn
            .query_row(
                "SELECT is_main FROM workspace_repos WHERE project_id = ?1 AND repo_id = ?2",
                params![project_id, repo_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        let Some(flag) = is_main else {
            return Ok(false);
        };
        if flag != 0 {
            return Err(ProjectWriteError::Invalid(
                "Cannot remove the main repository from a workspace".to_string(),
            ));
        }
        let affected = conn
            .execute(
                "DELETE FROM workspace_repos WHERE project_id = ?1 AND repo_id = ?2",
                params![project_id, repo_id],
            )
            .map_err(|e| ProjectWriteError::Db(e.to_string()))?;
        Ok(affected > 0)
    }

    pub fn set_repo_path_everywhere(&self, repo_id: &str, path: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let trimmed = path.trim();
        conn.execute(
            "UPDATE workspace_repos SET path = ?1 WHERE repo_id = ?2",
            params![trimmed, repo_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE projects SET path = ?1 WHERE id IN (SELECT project_id FROM workspace_repos WHERE repo_id = ?2 AND is_main = 1)",
            params![trimmed, repo_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn link_workspace_repo_github(
        &self,
        project_id: &str,
        old_repo_id: &str,
        github_repo: &str,
        remote_url: &str,
    ) -> Result<bool, String> {
        let new_repo_id = repo_id_for_github(github_repo);
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let conflict: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM workspace_repos WHERE project_id = ?1 AND repo_id = ?2 AND repo_id != ?3",
                params![project_id, new_repo_id, old_repo_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if conflict.is_some() {
            return Ok(false);
        }
        let affected = conn
            .execute(
                "UPDATE workspace_repos SET repo_id = ?1, github_repo = ?2, remote_url = ?3
                 WHERE project_id = ?4 AND repo_id = ?5",
                params![new_repo_id, github_repo, remote_url, project_id, old_repo_id],
            )
            .map_err(|e| e.to_string())?;
        if affected > 0 && new_repo_id != old_repo_id {
            let _ = conn.execute(
                "UPDATE orch_tasks SET repo_id = ?1 WHERE project_id = ?2 AND repo_id = ?3",
                params![new_repo_id, project_id, old_repo_id],
            );
        }
        Ok(affected > 0)
    }

    pub fn find_single_repo_project_by_github(
        &self,
        github_repo: &str,
    ) -> Result<Option<Project>, String> {
        let project_id: Option<String> = {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT r.project_id
                 FROM workspace_repos r
                 WHERE lower(r.github_repo) = lower(?1)
                   AND (SELECT COUNT(*) FROM workspace_repos r2 WHERE r2.project_id = r.project_id) = 1
                 LIMIT 1",
                params![github_repo],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        };
        match project_id {
            Some(id) => self.get_project(&id),
            None => Ok(None),
        }
    }

    pub fn delete_project(&self, id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE chats SET project_id = NULL WHERE project_id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        let _ = conn.execute(
            "DELETE FROM project_repo_indexes WHERE project_id = ?1",
            params![id],
        );
        let affected = conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
