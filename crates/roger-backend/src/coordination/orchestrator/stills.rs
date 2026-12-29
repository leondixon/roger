//! why: Pictures of HTML mockups for the results card, where eight live pages at once would be too
//! heavy. Taken on first request and kept until the mockup changes.

use super::routes::{artifact_html, SafeFileError};
use super::types::OrchArtifact;
use crate::coordination::state::AppState;
use crate::coordination::access::PreviewSigner;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const RETRY_AFTER: Duration = Duration::from_secs(300);

/// why: Each picture starts a browser.
static BROWSERS: Semaphore = Semaphore::const_new(2);
static FAILED: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(Mutex::default);

fn recently_failed(target: &PathBuf) -> bool {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.retain(|_, at| at.elapsed() < RETRY_AFTER);
    failed.contains_key(target)
}

pub async fn still(
    state: &AppState,
    signer: &PreviewSigner,
    artifact: &OrchArtifact,
) -> Result<Vec<u8>, SafeFileError> {
    let html = artifact_html(state, artifact)?;
    let prepared = super::artifacts::prepare_design_preview_html(&html, None, None, None);
    let mut hasher = DefaultHasher::new();
    prepared.hash(&mut hasher);
    let dir = state.db.artifact_media_dir.join(&artifact.id).join("still");
    let target = dir.join(format!("{:016x}.png", hasher.finish()));
    let internal = |e: std::io::Error| SafeFileError::Internal(format!("{}: {e}", target.display()));

    if target.is_file() {
        return tokio::fs::read(&target).await.map_err(internal);
    }
    let unavailable = || SafeFileError::NotFound("No picture of this mockup".to_string());
    if recently_failed(&target) {
        return Err(unavailable());
    }
    let _browser = BROWSERS
        .acquire()
        .await
        .map_err(|e| SafeFileError::Internal(e.to_string()))?;
    // why: Another request may have taken it while this one waited.
    if !target.is_file() {
        if recently_failed(&target) {
            return Err(unavailable());
        }
        if dir.is_dir() {
            tokio::fs::remove_dir_all(&dir).await.map_err(internal)?;
        }
        tokio::fs::create_dir_all(&dir).await.map_err(internal)?;
        let partial = dir.join("partial.png");
        let token = signer.sign(&artifact.id);
        // why: Through the preview route, whose policy keeps the page away from files and the API.
        let url = format!(
            "http://127.0.0.1:{}/api/orchestrator/artifacts/{}/preview?pt={token}",
            state.port, artifact.id
        );
        let taken = state
            .external
            .playwright_screenshot(
                &url,
                &partial,
                &["--viewport-size=1280,720", "--wait-for-timeout=800"],
            )
            .await;
        if let Err(e) = taken {
            eprintln!("[orchestrator] no picture of artifact {}: {e}", artifact.id);
            FAILED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(target.clone(), Instant::now());
            return Err(unavailable());
        }
        tokio::fs::rename(&partial, &target).await.map_err(internal)?;
    }
    tokio::fs::read(&target).await.map_err(internal)
}
