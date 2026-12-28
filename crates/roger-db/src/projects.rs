use super::{is_unique_constraint_error, Database};
use roger_backend_models::models::{CreateProjectReq, Project, UpdateProjectReq};
use roger_backend_models::ticket_prefix::{generate_ticket_prefix, normalize_ticket_prefix, validate_ticket_prefix};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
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
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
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
            ("linear_team_keys_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("linear_project_ids_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("ticket_prefix", "TEXT NOT NULL DEFAULT ''"),
            ("run_commands_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("default_node_id", "TEXT"),
            ("vault_secret_keys_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("vault_project_id", "TEXT"),
        ],
    )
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
            linear_team_keys: serde_json::from_str(&team_keys_raw).unwrap_or_default(),
            linear_project_ids: serde_json::from_str(&proj_ids_raw).unwrap_or_default(),
            run_commands: serde_json::from_str(&run_cmds_raw).unwrap_or_default(),
            default_node_id: r.get(14)?,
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
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id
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
        Ok(out)
    }

    pub fn get_project(&self, id: &str) -> Result<Option<Project>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id
             FROM projects WHERE id = ?1",
            params![id],
            Self::map_project_row,
        )
        .optional()
        .map_err(|e| e.to_string())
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

        conn.execute(
            "INSERT INTO projects (id, name, description, path, color, ticket_prefix, default_branch, default_use_worktree, auto_push_on_merge, linear_team_keys_json, linear_project_ids_json, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
            params![
                id,
                name,
                description,
                path,
                color,
                ticket_prefix,
                if default_use_worktree { 1 } else { 0 },
                if auto_push_on_merge { 1 } else { 0 },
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
            linear_team_keys,
            linear_project_ids,
            run_commands,
            default_node_id,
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
                "SELECT id, name, description, path, color, default_branch, default_use_worktree, auto_push_on_merge, created_at, updated_at, linear_team_keys_json, linear_project_ids_json, ticket_prefix, run_commands_json, default_node_id, vault_secret_keys_json, vault_project_id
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
        if let Some(path) = req.path {
            proj.path = path.trim().to_string();
        }
        if let Some(color) = req.color {
            let c = color.trim();
            if !c.is_empty() {
                proj.color = c.to_string();
            }
        }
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
            "UPDATE projects SET name = ?1, description = ?2, path = ?3, color = ?4, ticket_prefix = ?5, default_branch = ?6, default_use_worktree = ?7, auto_push_on_merge = ?8, linear_team_keys_json = ?9, linear_project_ids_json = ?10, run_commands_json = ?11, default_node_id = ?12, vault_secret_keys_json = ?13, vault_project_id = ?14, updated_at = ?15 WHERE id = ?16",
            params![
                proj.name,
                proj.description,
                proj.path,
                proj.color,
                proj.ticket_prefix,
                proj.default_branch,
                if proj.default_use_worktree { 1 } else { 0 },
                if proj.auto_push_on_merge { 1 } else { 0 },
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
        Ok(Some(proj))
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
