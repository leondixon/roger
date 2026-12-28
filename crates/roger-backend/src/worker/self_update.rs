use super::launchd::LAUNCHD_LABEL;
use super::protocol::{
    WorkerCapabilities, WorkerHubBuildInfo, WorkerMismatchKind, WORKER_PROTOCOL_VERSION,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub const BUILD_HEADER: &str = "x-roger-build";
pub const MAX_BUILD_BYTES: usize = 1024 * 1024 * 1024;
pub const HUB_REBUILT_ERR: &str =
    "This Mac's Roger binary was rebuilt without restarting. Restart Roger here first, then retry.";
const TRIAL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct UpdateTarget {
    pub exe: PathBuf,
    pub restart: Arc<dyn Fn() + Send + Sync>,
}

impl UpdateTarget {
    pub fn this_program() -> Result<Self, String> {
        let exe = std::env::current_exe()
            .and_then(|path| path.canonicalize())
            .map_err(|e| format!("Cannot find this program on disk: {e}"))?;
        let next = exe.clone();
        Ok(Self {
            exe,
            restart: Arc::new(move || restart(&next)),
        })
    }
}

/// why: under launchd a failing exit also ends the agents this worker started, and launchd then
/// starts the new build. Run by hand, nothing would start it again, so it replaces itself.
fn restart(exe: &Path) {
    if std::env::var("XPC_SERVICE_NAME").as_deref() == Ok(LAUNCHD_LABEL) {
        std::process::exit(75);
    }
    let err = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("[worker] cannot start the new build: {err}");
}

pub fn fingerprint(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn build_id() -> Option<&'static str> {
    static BUILD: OnceLock<Option<String>> = OnceLock::new();
    BUILD
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            fs::read(exe).ok().map(|bytes| fingerprint(&bytes))
        })
        .as_deref()
}

pub fn build_commit() -> Option<String> {
    option_env!("ROGER_GIT_COMMIT")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn hub_build_info() -> WorkerHubBuildInfo {
    WorkerHubBuildInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: build_commit(),
        build_id: build_id().map(str::to_string),
        protocol_version: WORKER_PROTOCOL_VERSION,
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

pub fn read_own_build() -> Result<(Vec<u8>, String), String> {
    let running = build_id().ok_or("Roger cannot read its own program file")?;
    let bytes = std::env::current_exe()
        .and_then(fs::read)
        .map_err(|e| format!("Roger cannot read its own program file: {e}"))?;
    if fingerprint(&bytes) != running {
        return Err(HUB_REBUILT_ERR.into());
    }
    Ok((bytes, running.to_string()))
}

pub fn classify_mismatch(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
) -> Option<WorkerMismatchKind> {
    if caps
        .protocol_version
        .is_some_and(|proto| proto != hub.protocol_version)
    {
        return Some(WorkerMismatchKind::ProtocolMismatch);
    }

    let worker_os = caps.os.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let worker_arch = caps.arch.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let platform_differs = (worker_os.is_some() || worker_arch.is_some())
        && (worker_os != Some(hub.os.as_str()) || worker_arch != Some(hub.arch.as_str()));
    if platform_differs {
        let same_release_commit = caps.worker_version.as_deref() == Some(hub.version.as_str())
            && hub.commit.is_some()
            && caps.commit == hub.commit;
        return (!same_release_commit).then_some(WorkerMismatchKind::PlatformMismatch);
    }

    let hub_build = hub
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let worker_build = caps
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (worker_build, hub_build) {
        (None, Some(_)) => Some(WorkerMismatchKind::MissingBuildId),
        (Some(theirs), Some(ours)) if theirs != ours => Some(WorkerMismatchKind::BuildMismatch),
        _ => None,
    }
}

pub fn can_push_binary(caps: &WorkerCapabilities, hub: &WorkerHubBuildInfo) -> bool {
    let same_platform = caps.os.as_deref() == Some(hub.os.as_str())
        && caps.arch.as_deref() == Some(hub.arch.as_str());
    same_platform && caps.can_self_update != Some(false) && hub.build_id.is_some()
}

pub async fn install(exe: &Path, bytes: &[u8], expected: &str) -> Result<(), String> {
    if bytes.is_empty() || fingerprint(bytes) != expected {
        return Err("The new build arrived damaged, so nothing was changed.".into());
    }
    let next = exe.with_extension("next");
    let result = try_and_swap(exe, &next, bytes).await;
    if result.is_err() {
        let _ = fs::remove_file(&next);
    }
    result
}

async fn try_and_swap(exe: &Path, next: &Path, bytes: &[u8]) -> Result<(), String> {
    let at = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    fs::write(next, bytes).map_err(|e| at(next, e))?;
    fs::set_permissions(next, fs::Permissions::from_mode(0o755)).map_err(|e| at(next, e))?;
    let trial = tokio::process::Command::new(next)
        .args(["worker", "help"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(TRIAL_TIMEOUT, trial)
        .await
        .map_err(|_| "The new build did not start, so the old one was kept.".to_string())?
        .map_err(|e| format!("The new build did not start, so the old one was kept: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "The new build did not start, so the old one was kept: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if exe.exists() {
        let previous = exe.with_extension("previous");
        fs::copy(exe, &previous).map_err(|e| at(&previous, e))?;
    }
    fs::rename(next, exe).map_err(|e| at(exe, e))
}
