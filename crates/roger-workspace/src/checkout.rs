pub use roger_protocol::{CheckoutFailure, CheckoutState};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

pub const DEFAULT_WORKER_PROJECTS_ROOT: &str = "~/coding";
pub const DEFAULT_LOCAL_PROJECTS_ROOT: &str = "~/Documents/coding";

pub type CheckoutProgressCallback = Arc<dyn Fn(CheckoutState) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct CheckoutRequest {
    pub repo_id: String,
    pub github_repo: String,
    pub remote_url: String,
    pub base_branch: Option<String>,
    pub projects_root: PathBuf,
    pub saved_path: Option<PathBuf>,
    pub github_token: Option<String>,
    pub allow_reclone_missing_saved: bool,
}

pub fn expand_projects_root(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Projects folder path is required".to_string());
    }
    if trimmed == "~" {
        return home_dir().ok_or_else(|| "Could not determine home directory".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = home_dir().ok_or_else(|| "Could not determine home directory".to_string())?;
        return Ok(home.join(rest));
    }
    Ok(PathBuf::from(trimmed))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn validate_and_prepare_projects_root(raw: &str) -> Result<PathBuf, String> {
    let path = expand_projects_root(raw)?;
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("Could not create projects folder '{}': {e}", path.display()))?;
    verify_dir_writable(&path)?;
    Ok(path)
}

pub fn verify_dir_writable(path: &Path) -> Result<(), String> {
    let probe = path.join(format!(".roger-write-check-{}", Uuid::new_v4()));
    std::fs::write(&probe, b"ok")
        .map_err(|e| format!("Cannot write to '{}': {e}", path.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

pub async fn ensure_checkout(
    _req: CheckoutRequest,
    _on_progress: Option<CheckoutProgressCallback>,
) -> Result<CheckoutState, String> {
    Err("Checkout engine not yet implemented".to_string())
}
