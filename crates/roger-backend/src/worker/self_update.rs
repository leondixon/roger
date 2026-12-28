use super::builds;
use super::launchd::LAUNCHD_LABEL;
use super::protocol::{
    WorkerCapabilities, WorkerHubBuildInfo, WorkerMismatchKind, WORKER_PROTOCOL_VERSION,
};
use std::cmp::Ordering;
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

/// why: under launchd or systemd a failing exit also ends the agents this worker started, and the
/// supervisor then starts the new build. Run by hand, nothing would start it again, so it replaces itself.
fn restart(exe: &Path) {
    if std::env::var("XPC_SERVICE_NAME").as_deref() == Ok(LAUNCHD_LABEL)
        || super::systemd::is_running_under_systemd()
    {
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

pub fn build_profile() -> Option<String> {
    option_env!("ROGER_BUILD_PROFILE")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn build_commit_epoch() -> Option<i64> {
    option_env!("ROGER_GIT_COMMIT_EPOCH")
        .and_then(|s| s.trim().parse::<i64>().ok())
}

pub fn built_at_epoch() -> Option<i64> {
    option_env!("ROGER_BUILD_EPOCH")
        .and_then(|s| s.trim().parse::<i64>().ok())
}

pub fn build_git_dirty() -> Option<bool> {
    match option_env!("ROGER_GIT_DIRTY")?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

pub fn hub_build_info() -> WorkerHubBuildInfo {
    WorkerHubBuildInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: build_commit(),
        build_id: build_id().map(str::to_string),
        build_profile: build_profile(),
        commit_epoch: build_commit_epoch(),
        built_at_epoch: built_at_epoch(),
        git_dirty: build_git_dirty(),
        protocol_version: WORKER_PROTOCOL_VERSION,
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64, Option<&str>)> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = trimmed.split('+').next()?;
    let (core, pre) = match without_build.split_once('-') {
        Some((core, pre)) if !pre.is_empty() => (core, Some(pre)),
        Some((core, _)) => (core, None),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');
    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ap), Some(bp)) => {
                let ord = match (ap.parse::<u64>(), bp.parse::<u64>()) {
                    (Ok(an), Ok(bn)) => an.cmp(&bn),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => ap.cmp(bp),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn compare_semver(a: &str, b: &str) -> Option<Ordering> {
    let (a_maj, a_min, a_pat, a_pre) = parse_semver(a)?;
    let (b_maj, b_min, b_pat, b_pre) = parse_semver(b)?;
    let core_ord = (a_maj, a_min, a_pat).cmp(&(b_maj, b_min, b_pat));
    if core_ord != Ordering::Equal {
        return Some(core_ord);
    }
    Some(match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(ap), Some(bp)) => compare_prerelease(ap, bp),
    })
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

pub fn worker_target_triple(caps: &WorkerCapabilities) -> Option<String> {
    caps.target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| builds::infer_target_triple(caps.os.as_deref(), caps.arch.as_deref()))
}

fn hub_target_triple(hub: &WorkerHubBuildInfo) -> Option<String> {
    builds::infer_target_triple(Some(&hub.os), Some(&hub.arch))
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

pub fn wanted_build_id(caps: &WorkerCapabilities, hub: &WorkerHubBuildInfo) -> Option<String> {
    wanted_build_id_with(caps, hub, |target| {
        builds::find_target_build(target).map(|b| b.sha256)
    })
}

fn wanted_build_id_with(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
    find_build: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let worker_target = worker_target_triple(caps)?;
    let hub_target = hub_target_triple(hub);
    if hub_target.as_deref() == Some(worker_target.as_str()) {
        non_empty_trimmed(hub.build_id.as_deref()).map(str::to_string)
    } else {
        find_build(&worker_target)
    }
}

pub fn classify_mismatch(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
) -> Option<WorkerMismatchKind> {
    classify_mismatch_with(caps, hub, |target| {
        builds::find_target_build(target).map(|b| b.sha256)
    })
}

pub(crate) fn classify_mismatch_with(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
    find_build: impl Fn(&str) -> Option<String>,
) -> Option<WorkerMismatchKind> {
    if caps
        .protocol_version
        .is_some_and(|proto| proto != hub.protocol_version)
    {
        return Some(WorkerMismatchKind::ProtocolMismatch);
    }

    let worker_commit = non_empty(caps.commit.as_deref());
    let hub_commit = non_empty(hub.commit.as_deref());
    let worker_version = non_empty(caps.worker_version.as_deref());
    let hub_version = non_empty(Some(hub.version.as_str()));
    let neither_dirty = caps.git_dirty != Some(true) && hub.git_dirty != Some(true);

    let worker_target = worker_target_triple(caps);
    let hub_target = hub_target_triple(hub);
    let reported_any_platform = non_empty(caps.target.as_deref()).is_some()
        || non_empty(caps.os.as_deref()).is_some()
        || non_empty(caps.arch.as_deref()).is_some();
    let same_target = match (&worker_target, &hub_target) {
        (Some(wt), Some(ht)) => wt == ht,
        _ => !reported_any_platform,
    };

    let worker_build = non_empty(caps.build_id.as_deref());
    if same_target {
        let hub_build = non_empty(hub.build_id.as_deref());
        match (worker_build, hub_build) {
            (Some(theirs), Some(ours)) if theirs == ours => return None,
            (None, Some(_)) => return Some(WorkerMismatchKind::MissingBuildId),
            (Some(_), Some(_)) => {}
            _ => return None,
        }
    } else if let Some(wanted_sha) = worker_target.as_deref().and_then(find_build) {
        match worker_build {
            None => return Some(WorkerMismatchKind::MissingBuildId),
            Some(theirs) if theirs == wanted_sha => return None,
            Some(_) => {}
        }
    } else {
        let same_release_commit = worker_version.is_some()
            && worker_version == hub_version
            && hub_commit.is_some()
            && worker_commit == hub_commit
            && neither_dirty;
        return (!same_release_commit).then_some(WorkerMismatchKind::PlatformMismatch);
    }

    let worker_profile = non_empty(caps.build_profile.as_deref());
    let hub_profile = non_empty(hub.build_profile.as_deref());
    let worker_has_no_provenance = worker_commit.is_none()
        && worker_profile.is_none()
        && caps.commit_epoch.is_none()
        && caps.built_at_epoch.is_none()
        && caps.git_dirty.is_none();
    if worker_has_no_provenance && (worker_version.is_none() || worker_version == hub_version) {
        return Some(WorkerMismatchKind::BuildMismatch);
    }

    if let (Some(wv), Some(hv)) = (worker_version, hub_version) {
        if let Some(ord) = compare_semver(hv, wv) {
            match ord {
                Ordering::Greater => return Some(WorkerMismatchKind::BuildMismatch),
                Ordering::Less => return Some(WorkerMismatchKind::WorkerNewer),
                Ordering::Equal => {}
            }
        }
    }

    let same_commit = worker_commit.is_some() && worker_commit == hub_commit;
    let different_profile =
        worker_profile.is_some() && hub_profile.is_some() && worker_profile != hub_profile;
    if same_commit && neither_dirty && different_profile {
        return Some(WorkerMismatchKind::DifferentProfile);
    }

    if let (Some(we), Some(he)) = (caps.commit_epoch, hub.commit_epoch) {
        match he.cmp(&we) {
            Ordering::Greater => return Some(WorkerMismatchKind::BuildMismatch),
            Ordering::Less => return Some(WorkerMismatchKind::WorkerNewer),
            Ordering::Equal => {}
        }
    }

    if same_commit && different_profile {
        return Some(WorkerMismatchKind::DifferentProfile);
    }

    if let (Some(wb), Some(hb)) = (caps.built_at_epoch, hub.built_at_epoch) {
        match hb.cmp(&wb) {
            Ordering::Greater => return Some(WorkerMismatchKind::BuildMismatch),
            Ordering::Less => return Some(WorkerMismatchKind::WorkerNewer),
            Ordering::Equal => {}
        }
    }

    Some(WorkerMismatchKind::DifferentBuild)
}

pub fn can_push_binary(caps: &WorkerCapabilities, hub: &WorkerHubBuildInfo) -> bool {
    caps.can_self_update != Some(false) && wanted_build_id(caps, hub).is_some()
}

pub fn missing_build_message(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
) -> Option<String> {
    missing_build_message_with(caps, hub, |target| {
        builds::find_target_build(target).map(|b| b.sha256)
    })
}

fn missing_build_message_with(
    caps: &WorkerCapabilities,
    hub: &WorkerHubBuildInfo,
    find_build: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let worker_target = worker_target_triple(caps)?;
    let hub_target = hub_target_triple(hub);
    if hub_target.as_deref() == Some(worker_target.as_str()) {
        return None;
    }
    if find_build(&worker_target).is_some() {
        return None;
    }
    let is_linux = caps
        .os
        .as_deref()
        .is_some_and(|os| os.trim().eq_ignore_ascii_case("linux"))
        || worker_target.contains("-linux-");
    if is_linux {
        Some("This Roger has no Linux build.".to_string())
    } else {
        Some(format!("This Roger has no build for {worker_target}."))
    }
}

pub fn read_build_for_worker(caps: &WorkerCapabilities) -> Result<(Vec<u8>, String), String> {
    let hub = hub_build_info();
    let worker_target = worker_target_triple(caps);
    let hub_target = hub_target_triple(&hub);
    if worker_target.is_some() && worker_target == hub_target {
        return read_own_build();
    }
    let target = worker_target.ok_or_else(|| {
        "Worker did not report its target platform; cannot select a build.".to_string()
    })?;
    builds::read_target_build(&target)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mac_hub() -> WorkerHubBuildInfo {
        WorkerHubBuildInfo {
            version: "0.9.1".to_string(),
            commit: Some("a522432".to_string()),
            build_id: Some("mac-sha-1".to_string()),
            protocol_version: WORKER_PROTOCOL_VERSION,
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn mixed_fleet_classify_and_wanted_build_id() {
        let hub = mac_hub();
        let linux_caps = WorkerCapabilities {
            os: Some("linux".to_string()),
            arch: Some("x86_64".to_string()),
            target: Some("x86_64-unknown-linux-gnu".to_string()),
            build_id: Some("linux-sha-old".to_string()),
            protocol_version: Some(WORKER_PROTOCOL_VERSION),
            can_self_update: Some(true),
            ..Default::default()
        };

        let no_builds = |_: &str| None;
        assert_eq!(
            classify_mismatch_with(&linux_caps, &hub, no_builds),
            Some(WorkerMismatchKind::PlatformMismatch)
        );
        assert_eq!(wanted_build_id_with(&linux_caps, &hub, no_builds), None);
        assert_eq!(
            missing_build_message_with(&linux_caps, &hub, no_builds).as_deref(),
            Some("This Roger has no Linux build.")
        );

        let with_linux_build = |target: &str| {
            (target == "x86_64-unknown-linux-gnu").then(|| "linux-sha-new".to_string())
        };
        assert_eq!(
            wanted_build_id_with(&linux_caps, &hub, with_linux_build).as_deref(),
            Some("linux-sha-new")
        );
        assert_eq!(
            classify_mismatch_with(&linux_caps, &hub, with_linux_build),
            Some(WorkerMismatchKind::BuildMismatch)
        );
        assert_eq!(
            missing_build_message_with(&linux_caps, &hub, with_linux_build),
            None
        );

        let mut updated_linux = linux_caps.clone();
        updated_linux.build_id = Some("linux-sha-new".to_string());
        assert_eq!(
            classify_mismatch_with(&updated_linux, &hub, with_linux_build),
            None
        );

        let mut legacy_linux = linux_caps.clone();
        legacy_linux.target = None;
        legacy_linux.build_id = None;
        assert_eq!(
            classify_mismatch_with(&legacy_linux, &hub, with_linux_build),
            Some(WorkerMismatchKind::MissingBuildId)
        );
    }

    #[test]
    fn missing_build_message_formats_non_linux_target() {
        let hub = mac_hub();
        let intel_mac = WorkerCapabilities {
            os: Some("macos".to_string()),
            arch: Some("x86_64".to_string()),
            target: Some("x86_64-apple-darwin".to_string()),
            build_id: Some("old".to_string()),
            protocol_version: Some(WORKER_PROTOCOL_VERSION),
            ..Default::default()
        };
        assert_eq!(
            missing_build_message_with(&intel_mac, &hub, |_| None).as_deref(),
            Some("This Roger has no build for x86_64-apple-darwin.")
        );
    }
}
