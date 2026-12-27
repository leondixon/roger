use crate::app::AppState;
use crate::models::{AppSettings, Chat, Project};
use std::path::PathBuf;

pub(crate) fn resolve_chat_workspace(
    state: &AppState,
    chat: &Chat,
    settings: &AppSettings,
) -> PathBuf {
    if let Some(wt) = chat
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wt_path = std::path::Path::new(wt);
        if wt_path.is_dir() {
            return wt_path.to_path_buf();
        }
    }
    resolve_project_workspace(state, chat.project_id.as_deref(), settings)
}

pub(crate) fn resolve_project_workspace(
    state: &AppState,
    project_id: Option<&str>,
    settings: &AppSettings,
) -> PathBuf {
    if let Some(pid) = project_id {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let p = proj.path.trim();
            if !p.is_empty() && std::path::Path::new(p).is_dir() {
                return PathBuf::from(p);
            }
        }
    }
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() && std::path::Path::new(cfg_dir).is_dir() {
        return PathBuf::from(cfg_dir);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// A chat's worktree, else its project's folder, else the configured working directory.
pub(crate) fn resolve_request_workspace(
    chat: Option<&Chat>,
    project: Option<&Project>,
    settings: &AppSettings,
) -> PathBuf {
    chat.and_then(|c| c.worktree_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| {
            project
                .map(|p| p.path.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
        })
        .or_else(|| {
            let configured = settings.antigravity_working_dir.trim();
            (!configured.is_empty())
                .then(|| PathBuf::from(configured))
                .filter(|p| p.is_dir())
        })
        .or_else(|| std::env::current_dir().ok().filter(|p| p.is_dir()))
        .unwrap_or_else(|| PathBuf::from("."))
}
