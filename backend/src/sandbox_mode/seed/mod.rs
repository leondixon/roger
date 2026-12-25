//! Fills an empty sandbox with the pixel fruit shop and its threads. Nothing here calls a model:
//! a model runs only once the user prompts or answers a card.

mod repo;
#[cfg(test)]
mod tests;
mod threads;

use crate::http::AppState;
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
        color: "#e5484d".to_string(),
        default_use_worktree: Some(true),
        auto_push_on_merge: Some(true),
        linear_team_keys: Some(vec!["FRUIT".to_string()]),
        linear_project_ids: None,
        ticket_prefix: None,
        run_commands: None,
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
        orchestration_dispatcher_agent: claude(),
        orchestration_dispatcher_model: haiku(),
        orchestration_main_agent: claude(),
        orchestration_main_model: haiku(),
        orchestration_build_agent: claude(),
        orchestration_build_model: haiku(),
        orchestration_sub_agent: claude(),
        orchestration_sub_model: haiku(),
        orchestration_chat_agent: claude(),
        orchestration_chat_model: haiku(),
        auto_resume_threads: Some(false),
        onboarding_completed_at: Some(Utc::now().to_rfc3339()),
        ..Default::default()
    })?;
    Ok(())
}
