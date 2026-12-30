use roger_db::Database;
use roger_backend_models::models::{AppSettings, Chat, Project};
use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

pub fn resolve_chat_workspace(
    db: &Database,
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
    resolve_project_workspace(db, chat.project_id.as_deref(), settings)
}

pub fn resolve_project_workspace(
    db: &Database,
    project_id: Option<&str>,
    settings: &AppSettings,
) -> PathBuf {
    if let Some(pid) = project_id {
        if let Ok(Some(proj)) = db.get_project(pid) {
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
pub fn resolve_request_workspace(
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

fn augmented_path_dirs() -> Vec<PathBuf> {
    let mut dirs_out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            dirs_out.push(p);
        }
    };

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            push_unique(dir);
        }
    }

    #[cfg(target_os = "macos")]
    let sys_dirs = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];
    #[cfg(not(target_os = "macos"))]
    let sys_dirs = ["/usr/local/bin", "/usr/bin"];
    for sys_dir in sys_dirs {
        push_unique(PathBuf::from(sys_dir));
    }

    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".local/share/vite-plus/bin",
            ".bun/bin",
            ".volta/bin",
            ".local/bin",
            ".asdf/shims",
            ".mise/shims",
            ".local/share/mise/shims",
            ".cargo/bin",
        ] {
            push_unique(home.join(rel));
        }

        // Support nvm-managed Node versions if present.
        let nvm_dir = home.join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&nvm_dir) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("bin"))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            if let Some(latest) = versions.pop() {
                push_unique(latest);
            }
        }
    }

    dirs_out
}

pub fn augmented_path_os() -> OsString {
    let dirs = augmented_path_dirs();
    env::join_paths(dirs).unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default())
}

pub const TOOL_PATH_ENV: &str = "ROGER_TOOL_PATH";

/// why: a login shell can replace the PATH it was given, which hides tools installed since.
pub fn with_tool_path(script: &str) -> String {
    format!("export PATH=\"$PATH:${TOOL_PATH_ENV}\"\n{script}")
}

pub fn find_executable_in_augmented_path(name: &str) -> Option<PathBuf> {
    for dir in augmented_path_dirs() {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}
