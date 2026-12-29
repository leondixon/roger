use super::wire::{RepoRef, DATABASE_FILE};
use crate::app::AppState;
use crate::coordination::orchestrator::nodes::worker_token_secret_key;
use crate::coordination::orchestrator::{store, OrchEvent};
use crate::db::Database;
use crate::events::ServerEvent;
use crate::hub::MACHINE_ID_FILE;
use crate::models::{AppSettings, PatchSettingsReq};
use crate::sync::{catalog, installed_journal};
use roger_backend_models::worker_types::{PatchWorkerReq, WorkerNodeStatus};
use roger_sync::Journal;
use roger_workspace::github::canonical_https_url;
use rusqlite::backup::Backup;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

const UNFINISHED: &str = "status <> 'cancelled' AND merged_at IS NULL AND acknowledged_at IS NULL \
     AND home_machine_id IS NULL";
const MEDIA_DIRS: [&str; 2] = ["attachments", "artifact-media"];
/// why: everything else at the top of the data folder is this Mac's keys or passing state.
const HUB_CONFIG_FILES: [&str; 4] = [
    "agents.json",
    "mcp_servers.json",
    "mcp_setups.json",
    "vault_cards.json",
];
const SECRETS_FILE: &str = "mcp_secrets.json";
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_WITHIN: Duration = Duration::from_secs(15);

pub struct CopySpec<'a> {
    pub source_machine: &'a str,
    pub source_name: &'a str,
    pub hub_machine: &'a str,
    pub mini_node: &'a str,
    pub handed: &'a [String],
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn rows(
    state: &AppState,
    sql: &str,
    params: &[&str],
) -> Result<Vec<(String, String, String)>, String> {
    state.db.with_conn(|conn| {
        conn.prepare(sql)
            .and_then(|mut statement| {
                statement
                    .query_map(rusqlite::params_from_iter(params), |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect()
            })
            .map_err(text)
    })
}

/// why: titles of threads with a turn running on any worker.
pub async fn busy_worker_threads(state: &AppState) -> Result<Vec<String>, String> {
    let on_workers = rows(
        state,
        "SELECT id, title, status FROM orch_tasks
         WHERE home_machine_id IS NULL AND node_id IN (SELECT id FROM worker_nodes)
         ORDER BY created_at, rowid",
        &[],
    )?;
    let mut busy = Vec::new();
    for (id, title, status) in on_workers {
        if matches!(status.as_str(), "running" | "needs_approval" | "testing")
            || state.orchestrator.is_task_active(&id).await
        {
            busy.push(title);
        }
    }
    Ok(busy)
}

/// why: ids of unfinished threads of this Mac whose files are on a worker other than `mini_node`.
pub fn handover_threads(state: &AppState, mini_node: &str) -> Result<Vec<String>, String> {
    let found = rows(
        state,
        &format!(
            "SELECT id, title, status FROM orch_tasks WHERE {UNFINISHED}
             AND node_id IN (SELECT id FROM worker_nodes WHERE id <> ?1)
             ORDER BY created_at, rowid"
        ),
        &[mini_node],
    )?;
    Ok(found.into_iter().map(|(id, _, _)| id).collect())
}

/// why: titles of unfinished threads whose files are on `node_id`.
pub fn unfinished_threads_on(state: &AppState, node_id: &str) -> Result<Vec<String>, String> {
    let found = rows(
        state,
        &format!(
            "SELECT id, title, status FROM orch_tasks WHERE {UNFINISHED} AND node_id = ?1
             ORDER BY created_at, rowid"
        ),
        &[node_id],
    )?;
    Ok(found.into_iter().map(|(_, title, _)| title).collect())
}

pub fn pause(state: &AppState) -> Result<(), String> {
    restore_settings(state, false, true)
}

pub fn restore_settings(
    state: &AppState,
    autopilot: bool,
    queue_paused: bool,
) -> Result<(), String> {
    let settings = state.db.patch_settings(PatchSettingsReq {
        ticket_manager_autopilot: Some(autopilot),
        compute_queue_paused: Some(queue_paused),
        ..Default::default()
    })?;
    crate::runtime::build_slots::apply_settings(&settings);
    state.compute.notify_change();
    state.events.publish(ServerEvent::SettingsUpdated(settings));
    state.workers.on_hub_config_changed(state.clone());
    Ok(())
}

/// why: symlinks are skipped, as they could lead anywhere on this Mac.
fn files_under(root: &Path, relative: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let dir = root.join(relative);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("read {}: {e}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("read {}: {e}", entry.path().display()))?;
        let path = relative.join(entry.file_name());
        if kind.is_dir() {
            files_under(root, &path, found)?;
        } else if kind.is_file() {
            found.push(path);
        }
    }
    Ok(())
}

fn is_config_file(name: &str) -> bool {
    !(name.starts_with('.')
        || name.starts_with(DATABASE_FILE)
        || name.contains(".tmp-")
        || name.ends_with(".lock")
        || name.ends_with(".log"))
}

fn backup_files(data_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let failed = |e: std::io::Error| format!("read {}: {e}", data_dir.display());
    for entry in fs::read_dir(data_dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if entry.file_type().map_err(failed)?.is_file() && is_config_file(&name.to_string_lossy()) {
            found.push(PathBuf::from(name));
        }
    }
    for dir in MEDIA_DIRS {
        files_under(data_dir, Path::new(dir), &mut found)?;
    }
    found.sort();
    Ok(found)
}

fn size_of(path: &Path) -> Result<u64, String> {
    match fs::metadata(path) {
        Ok(found) => Ok(found.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

pub fn data_size(state: &AppState) -> Result<u64, String> {
    let data_dir = &state.data_dir;
    let mut total = size_of(&data_dir.join(DATABASE_FILE))?
        + size_of(&data_dir.join(format!("{DATABASE_FILE}-wal")))?;
    for file in backup_files(data_dir)? {
        total += size_of(&data_dir.join(file))?;
    }
    Ok(total)
}

fn private_dir(path: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("create {}: {e}", path.display());
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700);
        builder.create(path).map_err(failed)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(failed)
    }
    #[cfg(not(unix))]
    builder.create(path).map_err(failed)
}

fn private_file(path: &Path) -> Result<fs::File, String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|e| format!("create {}: {e}", path.display()))
}

fn copy_files(from: &Path, to: &Path, files: &[PathBuf]) -> Result<(), String> {
    for file in files {
        let target = to.join(file);
        let mut folder = to.to_path_buf();
        for part in file.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            private_dir(&folder)?;
        }
        let failed = |e: std::io::Error| format!("copy {}: {e}", file.display());
        let mut source = fs::File::open(from.join(file)).map_err(failed)?;
        let mut copy = private_file(&target)?;
        std::io::copy(&mut source, &mut copy).map_err(failed)?;
        copy.sync_all().map_err(failed)?;
    }
    Ok(())
}

/// why: the file is made first, so it is never readable by others, not even while being filled.
fn copy_database(data_dir: &Path, to: &Path) -> Result<Connection, String> {
    private_file(to)?.flush().map_err(text)?;
    let from = data_dir.join(DATABASE_FILE);
    let source = Connection::open_with_flags(&from, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("open {}: {e}", from.display()))?;
    source.busy_timeout(BUSY_TIMEOUT).map_err(text)?;
    let mut copy = Connection::open(to).map_err(|e| format!("open {}: {e}", to.display()))?;
    Backup::new(&source, &mut copy)
        .and_then(|backup| backup.run_to_completion(i32::MAX, Duration::from_millis(100), None))
        .map_err(|e| format!("copy the database: {e}"))?;
    // why: a copy left in WAL mode cannot be sent or opened without its side files.
    copy.pragma_update(None, "journal_mode", "DELETE")
        .map_err(text)?;
    Ok(copy)
}

pub fn backup(state: &AppState, dest: &Path) -> Result<(), String> {
    private_dir(dest)?;
    let database = copy_database(&state.data_dir, &dest.join(DATABASE_FILE))?;
    database.close().map_err(|(_, e)| text(e))?;
    copy_files(&state.data_dir, dest, &backup_files(&state.data_dir)?)
}

/// why: returns the files written, relative to `out`.
pub fn safe_copy(
    state: &AppState,
    out: &Path,
    spec: &CopySpec<'_>,
) -> Result<Vec<PathBuf>, String> {
    private_dir(out)?;
    let database = copy_database(&state.data_dir, &out.join(DATABASE_FILE))?;
    prepare_for_hub(&database, spec)?;
    database.close().map_err(|(_, e)| text(e))?;

    let mut files: Vec<PathBuf> = HUB_CONFIG_FILES
        .iter()
        .filter(|name| state.data_dir.join(name).is_file())
        .map(PathBuf::from)
        .collect();
    for dir in MEDIA_DIRS {
        files_under(&state.data_dir, Path::new(dir), &mut files)?;
    }
    copy_files(&state.data_dir, out, &files)?;

    private_file(&out.join(MACHINE_ID_FILE))?
        .write_all(format!("{}\n", spec.hub_machine).as_bytes())
        .map_err(|e| format!("write {MACHINE_ID_FILE}: {e}"))?;
    files.extend([DATABASE_FILE.into(), MACHINE_ID_FILE.into()]);
    files.sort();
    Ok(files)
}

fn prepare_for_hub(conn: &Connection, spec: &CopySpec<'_>) -> Result<(), String> {
    // why: the hub clears the home of rows naming itself when it claims this database.
    for id in spec.handed {
        let changed = conn
            .execute(
                "UPDATE orch_tasks SET home_machine_id = ?2 WHERE id = ?1",
                [id, spec.hub_machine],
            )
            .map_err(text)?;
        if changed != 1 {
            return Err(format!("Thread '{id}' is missing from the copy."));
        }
    }

    catalog::init_tables(conn)?;
    Journal::install(conn, catalog::CATALOG, spec.source_machine).map_err(text)?;
    conn.execute(
        "INSERT INTO sync_machines(id,name) VALUES(?1,?2)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name WHERE name<>excluded.name",
        [spec.source_machine, spec.source_name],
    )
    .map_err(|e| format!("save this machine's name: {e}"))?;

    let hub_no_project_work = conn
        .query_row(
            "SELECT no_project_work FROM worker_nodes WHERE id = ?1",
            [spec.mini_node],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(text)?
        .unwrap_or(0)
        != 0;

    conn.execute("DELETE FROM worker_nodes WHERE id = ?1", [spec.mini_node])
        .map_err(text)?;
    conn.execute(
        "UPDATE projects SET default_node_id = NULL WHERE default_node_id = ?1",
        [spec.mini_node],
    )
    .map_err(text)?;
    conn.execute_batch(
        "UPDATE worker_nodes SET enabled = 0, status = 'offline';
         UPDATE projects SET path = '';
         UPDATE workspace_repos SET path = '';
         DELETE FROM sync_adopted;
         DELETE FROM sync_adopted_repos;
         DELETE FROM devices;
         DELETE FROM settings WHERE key = 'ready_engines';",
    )
    .map_err(|e| format!("clear this machine's data from the copy: {e}"))?;

    let kept = serde_json::to_string(spec.handed).map_err(text)?;
    conn.execute(
        "DELETE FROM acp_sessions WHERE chat_id NOT IN (SELECT value FROM json_each(?1))",
        [kept],
    )
    .map_err(text)?;

    clear_settings(conn, spec.mini_node, hub_no_project_work)?;
    // why: deleted rows stay readable in free pages until the file is rewritten.
    conn.execute_batch("VACUUM").map_err(text)
}

fn clear_settings(
    conn: &Connection,
    mini_node: &str,
    hub_no_project_work: bool,
) -> Result<(), String> {
    let saved = Database::setting_value(conn, "app")?;
    let mut settings: AppSettings = match saved {
        Some(json) => serde_json::from_str(&json).map_err(|e| format!("read settings: {e}"))?,
        None => AppSettings::default(),
    };
    let unset = AppSettings::default();
    settings.antigravity_cli_path = unset.antigravity_cli_path;
    settings.claude_cli_path = unset.claude_cli_path;
    settings.antigravity_working_dir = unset.antigravity_working_dir;
    settings.projects_root = unset.projects_root;
    settings.compute_max_concurrent_tasks = unset.compute_max_concurrent_tasks;
    settings.compute_max_heavy_commands = unset.compute_max_heavy_commands;
    settings
        .node_routing_excluded_nodes
        .retain(|node| node != "local" && node != mini_node);
    settings.local_no_project_work = hub_no_project_work;
    settings.ticket_manager_autopilot = false;
    settings.compute_queue_paused = true;
    let json = serde_json::to_string(&settings).map_err(text)?;
    Database::save_setting_value(conn, "app", &json)
}

/// why: the store skips what it cannot open, which would leave the hub short of a key unnoticed.
fn saved_key_names(data_dir: &Path) -> Result<Vec<String>, String> {
    let path = data_dir.join(SECRETS_FILE);
    let json = match fs::read_to_string(&path) {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let entries: BTreeMap<String, String> =
        serde_json::from_str(&json).map_err(|e| format!("parse {}: {e}", path.display()))?;
    Ok(entries.into_keys().collect())
}

pub fn export_keys(state: &AppState, mini_node: &str) -> Result<BTreeMap<String, String>, String> {
    let mut keys = state.mcp.secrets().export_prefix("")?;
    if let Some(name) = saved_key_names(&state.data_dir)?
        .into_iter()
        .find(|name| !keys.contains_key(name))
    {
        return Err(format!("The saved key '{name}' can't be unlocked."));
    }
    keys.remove(&worker_token_secret_key(mini_node));
    if let Some(node) = state.db.get_worker_node(mini_node)? {
        keys.remove(&node.token_secret_key);
    }
    Ok(keys)
}

pub fn repos(state: &AppState) -> Result<Vec<RepoRef>, String> {
    let mut repos = Vec::new();
    for project in state.db.list_projects()? {
        for repo in &project.repos {
            let Some(github_repo) = repo.github_repo.as_deref().filter(|name| !name.is_empty())
            else {
                continue;
            };
            repos.push(RepoRef {
                project_id: project.id.clone(),
                repo_id: repo.repo_id.clone(),
                github_repo: github_repo.to_string(),
                remote_url: repo
                    .remote_url
                    .clone()
                    .filter(|url| !url.is_empty())
                    .unwrap_or_else(|| canonical_https_url(github_repo)),
                default_branch: repo.default_branch.clone(),
            });
        }
    }
    Ok(repos)
}

fn set_enabled(state: &AppState, id: &str, enabled: bool) -> Result<(), String> {
    let patch = PatchWorkerReq {
        enabled: Some(enabled),
        ..Default::default()
    };
    state
        .db
        .update_worker_node(id, &patch)?
        .map(|_| ())
        .ok_or_else(|| format!("Worker '{id}' not found"))
}

pub async fn switch_workers_off(state: &AppState, ids: &[String]) -> Result<(), String> {
    // why: all are disabled first, so none is reconnected while another is still stopping.
    for id in ids {
        set_enabled(state, id, false)?;
    }
    for id in ids {
        state.workers.stop_connection(id, STOP_WITHIN).await?;
        state.db.update_worker_node_runtime(
            id,
            WorkerNodeStatus::Offline,
            None,
            None,
            None,
            None,
            None,
            None,
        )?;
    }
    state.workers.publish_views(state);
    Ok(())
}

pub async fn switch_workers_on(state: &AppState, ids: &[String]) -> Result<(), String> {
    for id in ids {
        set_enabled(state, id, true)?;
        state
            .workers
            .ensure_connection(state.clone(), id.clone())
            .await;
    }
    state.workers.publish_views(state);
    Ok(())
}

fn home_of(conn: &Connection, id: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT home_machine_id FROM orch_tasks WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )
    .optional()
    .map_err(text)?
    .ok_or_else(|| format!("Thread '{id}' not found"))
}

fn publish_tasks(state: &AppState, ids: &[String]) -> Result<(), String> {
    for id in ids {
        if let Some(task) = store::get_task(&state.db, id)? {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
    }
    Ok(())
}

/// why: all or none, so a failure part way leaves every thread where it was.
fn all_or_none(conn: &Connection, run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let transaction = conn.unchecked_transaction().map_err(text)?;
    run()?;
    transaction.commit().map_err(text)
}

pub fn hand_over(state: &AppState, ids: &[String], hub_machine: &str) -> Result<(), String> {
    let journal = installed_journal(state)?;
    state.db.with_conn(|conn| {
        all_or_none(conn, || {
            for id in ids {
                if home_of(conn, id)?.is_some_and(|home| home != hub_machine) {
                    return Err(format!("Thread '{id}' already lives on another machine."));
                }
                match &journal {
                    Some(journal) => journal
                        .hand_to(conn, "orch_tasks", id, hub_machine)
                        .map_err(text)?,
                    None => {
                        conn.execute(
                            "UPDATE orch_tasks SET home_machine_id = ?2 WHERE id = ?1",
                            [id, hub_machine],
                        )
                        .map_err(text)?;
                    }
                }
            }
            Ok(())
        })
    })?;
    publish_tasks(state, ids)
}

pub fn take_back(state: &AppState, ids: &[String]) -> Result<(), String> {
    let journal = installed_journal(state)?;
    state.db.with_conn(|conn| {
        all_or_none(conn, || {
            for id in ids {
                home_of(conn, id)?;
                match &journal {
                    Some(journal) => journal.adopt(conn, "orch_tasks", id).map_err(text)?,
                    None => {
                        conn.execute(
                            "UPDATE orch_tasks SET home_machine_id = NULL WHERE id = ?1",
                            [id],
                        )
                        .map_err(text)?;
                    }
                }
            }
            Ok(())
        })
    })?;
    publish_tasks(state, ids)
}
