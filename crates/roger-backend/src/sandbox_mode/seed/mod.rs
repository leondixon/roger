//! Fills an empty sandbox with the pixel fruit shop and its threads. Nothing here calls a model:
//! a model runs only once the user prompts or answers a card.

mod repo;
#[cfg(test)]
mod tests;
mod threads;

use crate::app::AppState;
use crate::models::{CreateProjectReq, PatchSettingsReq};
use chrono::Utc;
use std::path::Path;

/// The spelling the model pickers use.
const SETTINGS_MODEL: &str = "haiku-medium";

/// Written to the data folder once everything is in place, so that the launcher does not connect a
/// mockup to a half-filled shop.
pub const SEEDED_FILE: &str = "seeded";

pub async fn seed(state: &AppState) -> Result<(), String> {
    fill(state).await?;
    let marker = state.data_dir.join(SEEDED_FILE);
    std::fs::write(&marker, "").map_err(|e| format!("write {}: {e}", marker.display()))
}

pub async fn reseed(state: &AppState) -> Result<(), String> {
    let root = state
        .data_dir
        .parent()
        .ok_or("The sandbox data folder has no parent")?;

    let _ = state.orchestrator.cancel_all_active_tasks().await;
    {
        let mut streams = state.active_streams.lock().await;
        for (_, mut entry) in streams.drain() {
            if let Some(cancel) = entry.cancel_tx.take() {
                let _ = cancel.send(());
            }
        }
    }
    for pending in state.acp_manager.list_pending_permissions().await {
        let _ = state
            .acp_manager
            .resolve_permission(
                &pending.id,
                crate::models::PermissionDecisionReq {
                    outcome: "cancelled".to_string(),
                    option_id: None,
                },
            )
            .await;
    }

    state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .map_err(|e| e.to_string())?;
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA foreign_keys = OFF;")
            .map_err(|e| e.to_string())?;
        let clear_res = (|| -> Result<(), String> {
            for table in &tables {
                let escaped = table.replace('"', "\"\"");
                conn.execute(&format!("DELETE FROM \"{escaped}\""), [])
                    .map_err(|e| format!("clear {table}: {e}"))?;
            }
            if tables.iter().any(|t| t == "orch_ticket_counter") {
                conn.execute(
                    "INSERT OR REPLACE INTO orch_ticket_counter (id, last) VALUES (1, 0)",
                    [],
                )
                .map_err(|e| format!("reset orch_ticket_counter: {e}"))?;
            }
            Ok(())
        })();
        let fk_res = conn
            .execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|e| e.to_string());
        clear_res?;
        fk_res
    })?;

    for dir in [root.join("repos"), state.db.worktrees_dir.clone()] {
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .map_err(|e| format!("remove {}: {e}", dir.display()))?;
        }
    }
    std::fs::create_dir_all(&state.db.worktrees_dir)
        .map_err(|e| format!("create {}: {e}", state.db.worktrees_dir.display()))?;

    seed(state).await
}

async fn fill(state: &AppState) -> Result<(), String> {
    let root = state
        .data_dir
        .parent()
        .ok_or("The sandbox data folder has no parent")?;
    if let Some(home) = std::env::var_os("HOME") {
        super::agent::write_claude_settings(root, Path::new(&home))?;
    }
    if !state.db.list_projects()?.is_empty() {
        return Ok(());
    }
    let repo_dir = repo::create(&root.join("repos")).await?;
    save_settings(state, &repo_dir)?;
    let project = state.db.create_project(CreateProjectReq {
        name: "Pixel Fruit Shop".to_string(),
        description: "A tiny online greengrocer for fruit made of pixels".to_string(),
        path: Some(repo_dir.to_string_lossy().into_owned()),
        github: None,
        color: "#e5484d".to_string(),
        default_use_worktree: Some(true),
        auto_push_on_merge: Some(true),
        linear_team_keys: Some(vec!["FRUIT".to_string()]),
        linear_project_ids: None,
        ticket_prefix: None,
        run_commands: None,
        default_node_id: None,
        ..Default::default()
    })?;
    threads::create(state, &project.id, &repo_dir).await
}

fn save_settings(state: &AppState, repo_dir: &Path) -> Result<(), String> {
    let claude = || Some("claude".to_string());
    let haiku = || Some(SETTINGS_MODEL.to_string());
    state.db.patch_settings(PatchSettingsReq {
        user_name: Some("Robin".to_string()),
        claude_model: haiku(),
        // Edits land in disposable worktrees; anything else still asks.
        claude_permission_mode: Some("acceptEdits".to_string()),
        antigravity_working_dir: Some(repo_dir.to_string_lossy().into_owned()),
        linear_api_key: Some(super::stand_ins::LINEAR_API_KEY.to_string()),
        slack_user_token: Some(super::stand_ins::SLACK_USER_TOKEN.to_string()),
        orchestration_dispatch_agent: claude(),
        orchestration_dispatch_model: haiku(),
        orchestration_easy_agent: claude(),
        orchestration_easy_model: haiku(),
        orchestration_medium_agent: claude(),
        orchestration_medium_model: haiku(),
        orchestration_hard_agent: claude(),
        orchestration_hard_model: haiku(),
        orchestration_hardest_agent: claude(),
        orchestration_hardest_model: haiku(),
        orchestration_3d_build_agent: claude(),
        orchestration_3d_build_model: haiku(),
        orchestration_3d_design_agent: claude(),
        orchestration_3d_design_model: haiku(),
        orchestration_chat_agent: claude(),
        orchestration_chat_model: haiku(),
        orchestration_chat_fast_agent: claude(),
        orchestration_chat_fast_model: haiku(),
        auto_resume_threads: Some(false),
        onboarding_completed_at: Some(Utc::now().to_rfc3339()),
        ..Default::default()
    })?;
    Ok(())
}
