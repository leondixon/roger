//! why: Pictures of HTML mockups for the results card, where eight live pages at once would be too
//! heavy. Taken on first request and kept until the mockup changes.

use super::routes::{artifact_html, SafeFileError};
use super::types::OrchArtifact;
use crate::state::AppState;
use crate::access::PreviewSigner;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Semaphore};

const RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Clone)]
enum CaptureFailure {
    Unavailable,
    Internal(String),
}

type CaptureRx = watch::Receiver<Option<Result<(), CaptureFailure>>>;

/// why: Each picture starts a browser.
static BROWSERS: Semaphore = Semaphore::const_new(2);
static FAILED: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(Mutex::default);
static IN_FLIGHT: LazyLock<Mutex<HashMap<PathBuf, CaptureRx>>> = LazyLock::new(Mutex::default);

struct InFlightGuard(PathBuf);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

fn recently_failed(target: &Path) -> bool {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.retain(|_, at| at.elapsed() < RETRY_AFTER);
    failed.contains_key(target)
}

async fn prune_stale_stills(dir: &Path, keep: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path == keep {
            continue;
        }
        let is_partial = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".partial.png"));
        if !is_partial {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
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
    let hash = hasher.finish();
    let dir = state.db.artifact_media_dir.join(&artifact.id).join("still");
    let target = dir.join(format!("{hash:016x}.png"));
    let internal = |e: std::io::Error| SafeFileError::Internal(format!("{}: {e}", target.display()));

    if target.is_file() {
        return tokio::fs::read(&target).await.map_err(internal);
    }
    let unavailable = || SafeFileError::NotFound("No picture of this mockup".to_string());
    if recently_failed(&target) {
        return Err(unavailable());
    }

    // why: Coalesce per-target captures in a spawned task so concurrent requests do not delete
    // each other's directory and a disconnected client does not cancel an in-progress capture.
    let mut rx = {
        let mut in_flight = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = in_flight.get(&target) {
            existing.clone()
        } else {
            let (tx, rx) = watch::channel(None);
            in_flight.insert(target.clone(), rx.clone());
            let external = state.external.clone();
            let signer = signer.clone();
            let artifact_id = artifact.id.clone();
            let port = state.port;
            let dir = dir.clone();
            let target = target.clone();
            tokio::spawn(async move {
                let _guard = InFlightGuard(target.clone());
                let result = async {
                    let _browser = BROWSERS
                        .acquire()
                        .await
                        .map_err(|e| CaptureFailure::Internal(e.to_string()))?;
                    if target.is_file() {
                        return Ok(());
                    }
                    if recently_failed(&target) {
                        return Err(CaptureFailure::Unavailable);
                    }
                    tokio::fs::create_dir_all(&dir)
                        .await
                        .map_err(|e| CaptureFailure::Internal(format!("{}: {e}", dir.display())))?;
                    let partial = dir.join(format!("{hash:016x}.partial.png"));
                    let token = signer.sign(&artifact_id);
                    // why: Through the preview route, whose policy keeps the page away from files and the API.
                    let url = format!(
                        "http://127.0.0.1:{port}/api/orchestrator/artifacts/{artifact_id}/preview?pt={token}"
                    );
                    let taken = external
                        .playwright_screenshot(
                            &url,
                            &partial,
                            &["--viewport-size=1280,720", "--wait-for-timeout=800"],
                        )
                        .await;
                    if let Err(e) = taken {
                        let _ = tokio::fs::remove_file(&partial).await;
                        eprintln!("[orchestrator] no picture of artifact {artifact_id}: {e}");
                        FAILED
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(target.clone(), Instant::now());
                        return Err(CaptureFailure::Unavailable);
                    }
                    tokio::fs::rename(&partial, &target).await.map_err(|e| {
                        CaptureFailure::Internal(format!("{}: {e}", target.display()))
                    })?;
                    prune_stale_stills(&dir, &target).await;
                    Ok(())
                }
                .await;
                let _ = tx.send(Some(result));
            });
            rx
        }
    };

    let outcome = rx
        .wait_for(Option::is_some)
        .await
        .map_err(|_| SafeFileError::Internal("Mockup picture capture stopped unexpectedly".to_string()))?
        .as_ref()
        .cloned()
        .expect("wait_for ensured Some");
    match outcome {
        Ok(()) => tokio::fs::read(&target).await.map_err(internal),
        Err(CaptureFailure::Unavailable) => Err(unavailable()),
        Err(CaptureFailure::Internal(msg)) => Err(SafeFileError::Internal(msg)),
    }
}
