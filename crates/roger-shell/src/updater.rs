//! Updates the app from GitHub releases, without a Developer ID.
//!
//! macOS installers refuse unsigned builds, so this downloads the release zip, checks it against
//! the SHA-512 in electron-builder's `latest-mac.yml`, and swaps the app bundle after quitting.
//! Files the app downloads itself carry no quarantine flag, so Gatekeeper does not stop them.
//!
//! The bundle's `app-update.yml` names the repository. Without that file the updater is off.

use anyhow::{bail, ensure, Context, Result};
use base64::Engine;
use roger_core::{AppUpdateState, AppUpdateStatus};
use sha2::{Digest, Sha512};
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{self, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const PROGRESS_STEP: f64 = 0.02;

const SWAP_SCRIPT: &str = r#"#!/bin/bash
PID="$1"; TARGET="$2"; STAGED="$3"; BACKUP="$TARGET.previous"
while kill -0 "$PID" 2>/dev/null; do sleep 0.2; done
rm -rf "$BACKUP"
if mv "$TARGET" "$BACKUP" && mv "$STAGED" "$TARGET"; then
  rm -rf "$BACKUP"
elif [ -d "$BACKUP" ] && [ ! -d "$TARGET" ]; then
  mv "$BACKUP" "$TARGET"
fi
open "$TARGET"
"#;

type OnStatus = Arc<dyn Fn(AppUpdateStatus) + Send + Sync>;

#[derive(Clone)]
pub struct Updater {
    releases_url: Option<String>,
    bundle: Option<PathBuf>,
    /// The name of the program inside the bundle.
    executable: OsString,
    progress: Arc<Mutex<Progress>>,
    on_status: OnStatus,
}

struct Progress {
    status: AppUpdateStatus,
    asset: Option<Asset>,
    staged: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    version: String,
    file: FeedFile,
}

impl Updater {
    /// Reads the publish target from the running app bundle. `ROGER_UPDATE_RELEASES_URL` replaces
    /// it when `ROGER_UPDATER_ENABLED=1`, for trying a release out.
    pub fn from_environment(
        current_version: &str,
        on_status: impl Fn(AppUpdateStatus) + Send + Sync + 'static,
    ) -> Result<Self> {
        let program = std::env::current_exe()?;
        let bundle = app_bundle(&program);
        let executable = program
            .file_name()
            .context("the running program has no name")?;
        let is_forced = std::env::var("ROGER_UPDATER_ENABLED").is_ok_and(|v| v == "1");
        let override_url = std::env::var("ROGER_UPDATE_RELEASES_URL")
            .ok()
            .filter(|url| is_forced && !url.is_empty());
        let releases_url = match (override_url, &bundle) {
            (Some(url), _) => Some(url),
            (None, Some(bundle)) => published_releases(bundle)?,
            (None, None) => None,
        };
        Ok(Self::new(
            current_version,
            releases_url,
            bundle,
            executable,
            on_status,
        ))
    }

    fn new(
        current_version: &str,
        releases_url: Option<String>,
        bundle: Option<PathBuf>,
        executable: &OsStr,
        on_status: impl Fn(AppUpdateStatus) + Send + Sync + 'static,
    ) -> Self {
        let status = AppUpdateStatus {
            enabled: releases_url.is_some(),
            current_version: current_version.to_string(),
            ..Default::default()
        };
        Self {
            releases_url,
            bundle,
            executable: executable.to_os_string(),
            progress: Arc::new(Mutex::new(Progress {
                status,
                asset: None,
                staged: None,
            })),
            on_status: Arc::new(on_status),
        }
    }

    pub fn status(&self) -> AppUpdateStatus {
        self.lock().status.clone()
    }

    pub async fn check(&self) -> AppUpdateStatus {
        let Some(releases_url) = &self.releases_url else {
            return self.status();
        };
        let is_busy = matches!(
            self.lock().status.state,
            AppUpdateState::Checking | AppUpdateState::Downloading | AppUpdateState::Ready
        );
        if is_busy {
            return self.status();
        }
        self.update(|p| {
            p.status.state = AppUpdateState::Checking;
            p.status.error = None;
        });
        let feed = fetch_feed(releases_url).await;
        self.update(|p| p.finish_check(feed, releases_url, now_ms()))
    }

    pub async fn download(&self) -> AppUpdateStatus {
        let (asset, releases_url) = {
            let progress = self.lock();
            match (&progress.asset, &self.releases_url) {
                (Some(asset), Some(url)) if progress.status.state == AppUpdateState::Available => {
                    (asset.clone(), url.clone())
                }
                _ => return progress.status.clone(),
            }
        };
        if let Err(blocker) = installable_bundle(self.bundle.as_deref()) {
            return self.update(|p| {
                p.status.state = AppUpdateState::Error;
                p.status.error = Some(blocker.to_string());
            });
        }
        self.update(|p| {
            p.status.state = AppUpdateState::Downloading;
            p.status.progress = 0.0;
            p.status.error = None;
        });
        let staged = self.stage(&asset, &releases_url).await;
        self.update(|p| match staged {
            Ok(staged) => {
                p.staged = Some(staged);
                p.status.state = AppUpdateState::Ready;
                p.status.progress = 1.0;
            }
            Err(error) => {
                p.status.state = AppUpdateState::Available;
                p.status.progress = 0.0;
                p.status.error = Some(format!("{error:#}"));
            }
        })
    }

    /// Starts the script that swaps the bundle once this process has ended. Quit the app next.
    pub fn install(&self) -> Result<()> {
        let staged = {
            let progress = self.lock();
            match &progress.staged {
                Some(staged) if progress.status.state == AppUpdateState::Ready => staged.clone(),
                _ => bail!("No downloaded update to install"),
            }
        };
        let bundle = installable_bundle(self.bundle.as_deref())?;
        let script = staged
            .parent()
            .and_then(Path::parent)
            .context("the staged update has no folder")?
            .join("swap.sh");
        std::fs::write(&script, SWAP_SCRIPT)
            .with_context(|| format!("failed to write {}", script.display()))?;
        swap_command(&script, std::process::id(), bundle, &staged)
            .spawn()
            .context("failed to start the update")?;
        Ok(())
    }

    async fn stage(&self, asset: &Asset, releases_url: &str) -> Result<PathBuf> {
        // why: two downloads can start in the same millisecond.
        static NEXT_DOWNLOAD: AtomicU64 = AtomicU64::new(0);
        let work_dir = std::env::temp_dir().join(format!(
            "roger-update-{}-{}-{}-{}",
            asset.version,
            std::process::id(),
            now_ms(),
            NEXT_DOWNLOAD.fetch_add(1, atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&work_dir)
            .with_context(|| format!("failed to create {}", work_dir.display()))?;
        let zip = work_dir.join("update.zip");
        self.fetch_asset(asset, releases_url, &zip).await?;

        let extracted = work_dir.join("app");
        run(
            "/usr/bin/ditto",
            &["-x".as_ref(), "-k".as_ref(), &zip, &extracted],
        )
        .await?;
        let staged = std::fs::read_dir(&extracted)
            .with_context(|| format!("failed to read {}", extracted.display()))?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            .context("Downloaded update did not contain an app")?;
        // why: the Electron app is published under the same name, and must not replace this one.
        ensure!(
            staged
                .join("Contents/MacOS")
                .join(&self.executable)
                .is_file(),
            "The published update is a different version of Roger that can't replace this one."
        );
        std::fs::remove_file(&zip)
            .with_context(|| format!("failed to remove {}", zip.display()))?;
        Ok(staged)
    }

    async fn fetch_asset(&self, asset: &Asset, releases_url: &str, zip: &Path) -> Result<()> {
        let mut url = url::Url::parse(releases_url)?;
        url.path_segments_mut()
            .map_err(|()| anyhow::anyhow!("{releases_url} cannot have a path"))?
            .pop_if_empty()
            .extend(["download", &format!("v{}", asset.version), &asset.file.url]);
        let mut response = reqwest::get(url).await.context("Download failed")?;
        ensure!(
            response.status().is_success(),
            "Download failed: HTTP {}",
            response.status().as_u16()
        );
        let total = asset.file.size.or(response.content_length()).unwrap_or(0);
        let mut file = std::fs::File::create(zip)
            .with_context(|| format!("failed to create {}", zip.display()))?;
        let mut hash = Sha512::new();
        let mut received = 0u64;
        let mut reported = 0.0;
        while let Some(chunk) = response.chunk().await.context("Download failed")? {
            hash.update(&chunk);
            file.write_all(&chunk)
                .with_context(|| format!("failed to write {}", zip.display()))?;
            received += chunk.len() as u64;
            let progress = if total == 0 {
                0.0
            } else {
                (received as f64 / total as f64).min(1.0)
            };
            if progress - reported >= PROGRESS_STEP {
                reported = progress;
                self.update(|p| p.status.progress = progress);
            }
        }
        let digest = base64::engine::general_purpose::STANDARD.encode(hash.finalize());
        ensure!(
            digest == asset.file.sha512,
            "Downloaded update failed its checksum. Try again."
        );
        Ok(())
    }

    fn update(&self, change: impl FnOnce(&mut Progress)) -> AppUpdateStatus {
        let status = {
            let mut progress = self.lock();
            change(&mut progress);
            progress.status.clone()
        };
        (self.on_status)(status.clone());
        status
    }

    fn lock(&self) -> MutexGuard<'_, Progress> {
        self.progress
            .lock()
            .expect("no holder of the update lock can panic")
    }
}

impl Progress {
    fn finish_check(&mut self, feed: Result<Feed>, releases_url: &str, now_ms: u64) {
        let asset = feed.and_then(|feed| feed.asset_for(node_arch()));
        let status = &mut self.status;
        match asset {
            Ok(asset) => {
                status.latest_version = Some(asset.version.clone());
                status.checked_at = Some(now_ms);
                if is_newer(&asset.version, &status.current_version) {
                    status.state = AppUpdateState::Available;
                    status.release_url = Some(format!("{releases_url}/tag/v{}", asset.version));
                    self.asset = Some(asset);
                } else {
                    status.state = AppUpdateState::UpToDate;
                }
            }
            Err(error) => {
                status.state = AppUpdateState::Error;
                status.error = Some(format!("{error:#}"));
            }
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

async fn fetch_feed(releases_url: &str) -> Result<Feed> {
    let response = reqwest::Client::new()
        .get(format!("{releases_url}/latest/download/latest-mac.yml"))
        .header("Cache-Control", "no-store")
        .send()
        .await
        .context("Update check failed")?;
    ensure!(
        response.status().is_success(),
        "Update check failed: HTTP {}",
        response.status().as_u16()
    );
    Ok(Feed::parse(&response.text().await?))
}

async fn run(program: &str, args: &[&Path]) -> Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    let output = std::thread::spawn(move || command.output());
    while !output.is_finished() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let output = output
        .join()
        .map_err(|_| anyhow::anyhow!("{program} could not be watched"))?
        .with_context(|| format!("failed to run {program}"))?;
    ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

fn swap_command(script: &Path, pid: u32, bundle: &Path, staged: &Path) -> std::process::Command {
    use std::process::Stdio;
    let mut command = std::process::Command::new("/bin/bash");
    command
        .arg(script)
        .arg(pid.to_string())
        .args([bundle, staged])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // why: the script has to outlive this process and its terminal.
        command.process_group(0);
    }
    command
}

fn app_bundle(executable: &Path) -> Option<PathBuf> {
    let bundle = executable.ancestors().nth(3)?;
    bundle
        .extension()
        .is_some_and(|ext| ext == "app")
        .then(|| bundle.to_path_buf())
}

/// The bundle an update may replace, or the reason, in the user's words, why there is none.
fn installable_bundle(bundle: Option<&Path>) -> Result<&Path> {
    let Some(bundle) = bundle else {
        bail!("Roger is not running from an app bundle.");
    };
    let path = bundle.to_string_lossy();
    if path.starts_with("/Volumes/") || path.contains("/AppTranslocation/") {
        bail!("Move Roger to your Applications folder, reopen it, then update.");
    }
    let folder = bundle.parent().unwrap_or(bundle);
    if !is_writable(folder) {
        bail!(
            "Roger can't write to {}. Move it to your Applications folder.",
            folder.display()
        );
    }
    Ok(bundle)
}

#[cfg(target_os = "macos")]
fn is_writable(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the path is a NUL-terminated string that lives for the length of the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(target_os = "macos"))]
fn is_writable(_folder: &Path) -> bool {
    false
}

fn published_releases(bundle: &Path) -> Result<Option<String>> {
    let path = bundle.join("Contents/Resources/app-update.yml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", path.display()));
        }
    };
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':').map(unquote))
    };
    match (field("provider"), field("owner"), field("repo")) {
        (Some(provider), Some(owner), Some(repo)) if provider == "github" => {
            Ok(Some(format!("https://github.com/{owner}/{repo}/releases")))
        }
        _ => bail!(
            "{} needs a github provider with owner and repo",
            path.display()
        ),
    }
}

fn unquote(raw: &str) -> String {
    raw.trim().trim_matches(['\'', '"']).to_string()
}

fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct FeedFile {
    url: String,
    sha512: String,
    size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Feed {
    version: Option<String>,
    files: Vec<FeedFile>,
}

impl Feed {
    /// Reads the parts of `latest-mac.yml` that electron-builder always writes the same way.
    fn parse(text: &str) -> Self {
        let mut feed = Self::default();
        let mut is_in_file = false;
        for line in text.lines() {
            let entry = line.trim_start();
            if let Some(version) = line.strip_prefix("version:") {
                feed.version = Some(unquote(version));
                is_in_file = false;
            } else if let Some(url) = entry
                .strip_prefix('-')
                .and_then(|item| item.trim_start().strip_prefix("url:"))
            {
                feed.files.push(FeedFile {
                    url: unquote(url),
                    ..Default::default()
                });
                is_in_file = true;
            } else if entry.len() == line.len() {
                is_in_file = false;
            } else if let (true, Some(file)) = (is_in_file, feed.files.last_mut()) {
                if let Some(sha512) = entry.strip_prefix("sha512:") {
                    file.sha512 = unquote(sha512);
                } else if let Some(size) = entry.strip_prefix("size:") {
                    file.size = size.trim().parse().ok();
                }
            }
        }
        feed
    }

    fn asset_for(self, arch: &str) -> Result<Asset> {
        let file = self.files.into_iter().find(|file| {
            file.url.ends_with(".zip") && file.url.contains(arch) && !file.sha512.is_empty()
        });
        match (self.version, file) {
            (Some(version), Some(file)) if parse_version(&version).is_some() => {
                Ok(Asset { version, file })
            }
            _ => bail!("Update feed is missing a zip for this Mac"),
        }
    }
}

fn parse_version(raw: &str) -> Option<([u64; 3], Vec<&str>)> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let (core, prerelease) = match raw.split_once('-') {
        Some((_, "")) => return None,
        Some((core, prerelease)) => (core, prerelease.split('.').collect()),
        None => (raw, Vec::new()),
    };
    let numbers: Vec<u64> = core
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    Some((numbers.try_into().ok()?, prerelease))
}

fn is_newer(latest: &str, current: &str) -> bool {
    let (Some((latest, latest_pre)), Some((current, current_pre))) =
        (parse_version(latest), parse_version(current))
    else {
        return false;
    };
    latest
        .cmp(&current)
        .then_with(|| compare_prerelease(&latest_pre, &current_pre))
        .is_gt()
}

// why: semantic versioning ranks numbers below words, a longer list above its own prefix, and any
// prerelease below the release itself.
fn compare_prerelease(a: &[&str], b: &[&str]) -> Ordering {
    if a.is_empty() || b.is_empty() {
        return b.len().cmp(&a.len());
    }
    for (a, b) in a.iter().zip(b) {
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };
        if order.is_ne() {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_text(version: &str, sha512: &str) -> String {
        format!(
            "version: {version}\nfiles:\n  - url: Roger-{version}-{arch}-mac.zip\n    \
             sha512: {sha512}\n    size: 12\n  - url: Roger-{version}-{arch}.dmg\n    \
             sha512: other\npath: Roger.zip\nsha512: top-level\nreleaseDate: '2026-01-01'\n",
            arch = node_arch()
        )
    }

    fn updater(current: &str) -> Updater {
        Updater::new(
            current,
            Some("https://example.com/releases".into()),
            None,
            OsStr::new("roger-app"),
            |_| {},
        )
    }

    #[test]
    fn versions_follow_semver_precedence() {
        let ascending = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.10.0",
            "v2.0.0",
        ];
        for pair in ascending.windows(2) {
            assert!(is_newer(pair[1], pair[0]), "{} > {}", pair[1], pair[0]);
            assert!(!is_newer(pair[0], pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0", "0.9.0"));
        assert!(!is_newer("nonsense", "0.9.0"));
    }

    #[test]
    fn the_feed_gives_the_zip_for_this_mac_with_its_own_checksum() {
        let asset = Feed::parse(&feed_text("1.2.3", "abc=="))
            .asset_for(node_arch())
            .unwrap();
        assert_eq!(asset.version, "1.2.3");
        assert_eq!(asset.file.sha512, "abc==");
        assert_eq!(asset.file.size, Some(12));
        assert!(Feed::parse(&feed_text("1.2.3", "abc"))
            .asset_for("mips")
            .is_err());
        assert!(Feed::parse("<html>").asset_for(node_arch()).is_err());
    }

    #[test]
    fn a_check_ends_available_up_to_date_or_in_error() {
        let outcome = |current: &str, feed: Result<Feed>| {
            let updater = updater(current);
            updater.update(|p| p.finish_check(feed, "https://example.com/releases", 7))
        };
        let feed = || Ok(Feed::parse(&feed_text("1.2.3", "abc")));

        let available = outcome("1.2.2", feed());
        assert_eq!(available.state, AppUpdateState::Available);
        assert_eq!(available.checked_at, Some(7));
        assert_eq!(
            available.release_url.as_deref(),
            Some("https://example.com/releases/tag/v1.2.3")
        );
        assert_eq!(outcome("1.2.3", feed()).state, AppUpdateState::UpToDate);
        let failed = outcome("1.2.2", Err(anyhow::anyhow!("offline")));
        assert_eq!(failed.state, AppUpdateState::Error);
        assert_eq!(failed.error.as_deref(), Some("offline"));
    }

    #[test]
    fn nothing_installs_before_a_download_or_outside_a_bundle() {
        assert!(updater("1.0.0").install().is_err());
        let blocked = |path: &str| {
            installable_bundle(Some(Path::new(path)))
                .unwrap_err()
                .to_string()
        };
        assert!(blocked("/Volumes/Roger/Roger.app").contains("Applications folder"));
        assert!(blocked("/private/x/AppTranslocation/y/Roger.app").contains("Applications folder"));
        assert!(blocked("/System/Roger.app").contains("can't write"));
        assert!(installable_bundle(None).is_err());
        assert_eq!(
            app_bundle(Path::new("/A/Roger.app/Contents/MacOS/roger-app")),
            Some(PathBuf::from("/A/Roger.app"))
        );
        assert_eq!(app_bundle(Path::new("/target/debug/roger-app")), None);
    }

    #[test]
    fn the_status_reads_like_the_electron_one() {
        let json = serde_json::to_value(updater("1.0.0").status()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "enabled": true, "state": "idle", "currentVersion": "1.0.0",
                "latestVersion": null, "progress": 0.0, "error": null,
                "releaseUrl": null, "checkedAt": null
            })
        );
        assert_eq!(
            serde_json::to_value(AppUpdateState::UpToDate).unwrap(),
            "up-to-date"
        );
    }

    #[cfg(target_os = "macos")]
    mod install {
        use super::*;
        use std::io::Read;
        use std::net::TcpListener;
        use std::process::Command;

        fn make_app(dir: &Path, version: &str) -> PathBuf {
            let app = dir.join("Roger.app");
            std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
            std::fs::write(app.join("Contents/MacOS/roger-app"), "").unwrap();
            std::fs::write(app.join("Contents/version"), version).unwrap();
            app
        }

        fn version_of(app: &Path) -> String {
            std::fs::read_to_string(app.join("Contents/version")).unwrap()
        }

        fn serve_release(feed: String, zip: Vec<u8>) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}/releases", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let mut request = [0; 4096];
                    let len = stream.read(&mut request).unwrap();
                    let request = String::from_utf8_lossy(&request[..len]).into_owned();
                    let path = request.split(' ').nth(1).unwrap_or_default();
                    let (status, body) = match path {
                        "/releases/latest/download/latest-mac.yml" => ("200 OK", feed.as_bytes()),
                        p if p.starts_with("/releases/download/v2.0.0/Roger-") => {
                            ("200 OK", zip.as_slice())
                        }
                        _ => ("404 Not Found", &[][..]),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                }
            });
            address
        }

        #[tokio::test]
        async fn a_release_is_downloaded_checked_and_swapped_in() {
            let dir = std::env::temp_dir().join(format!("roger-updater-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let installed = make_app(&dir.join("installed"), "1.0.0");
            let released = make_app(&dir.join("released"), "2.0.0");
            let zip = dir.join("release.zip");
            let is_zipped = Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .args([&released, &zip])
                .status()
                .unwrap();
            assert!(is_zipped.success());
            let zip = std::fs::read(&zip).unwrap();
            let sha512 =
                base64::engine::general_purpose::STANDARD.encode(Sha512::digest(zip.as_slice()));

            let new_updater = |sha512: &str, executable: &str| {
                let url = serve_release(feed_text("2.0.0", sha512), zip.clone());
                Updater::new(
                    "1.0.0",
                    Some(url),
                    Some(installed.clone()),
                    OsStr::new(executable),
                    |_| {},
                )
            };

            let foreign = new_updater(&sha512, "another-program");
            foreign.check().await;
            let status = foreign.download().await;
            assert!(status.error.unwrap().contains("different version"));
            assert!(foreign.install().is_err());

            let tampered = new_updater("not-the-checksum", "roger-app");
            tampered.check().await;
            let status = tampered.download().await;
            assert_eq!(status.state, AppUpdateState::Available);
            assert!(status.error.unwrap().contains("checksum"));
            assert!(tampered.install().is_err());

            let updater = new_updater(&sha512, "roger-app");
            assert_eq!(updater.check().await.state, AppUpdateState::Available);
            let status = updater.download().await;
            assert_eq!(status.error, None);
            assert_eq!(status.state, AppUpdateState::Ready);
            assert_eq!(version_of(&installed), "1.0.0");

            let staged = updater.lock().staged.clone().unwrap();
            let bin = dir.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let opened = dir.join("opened");
            let open = bin.join("open");
            std::fs::write(
                &open,
                format!("#!/bin/sh\necho \"$1\" > '{}'\n", opened.display()),
            )
            .unwrap();
            assert!(Command::new("/bin/chmod")
                .arg("+x")
                .arg(&open)
                .status()
                .unwrap()
                .success());
            let script = dir.join("swap.sh");
            std::fs::write(&script, SWAP_SCRIPT).unwrap();
            let mut quitting_app = Command::new("/bin/sleep").arg("0.5").spawn().unwrap();
            let mut swap = swap_command(&script, quitting_app.id(), &installed, &staged)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .spawn()
                .unwrap();
            assert_eq!(version_of(&installed), "1.0.0");
            quitting_app.wait().unwrap();
            assert!(swap.wait().unwrap().success());

            assert_eq!(version_of(&installed), "2.0.0");
            assert!(!dir.join("installed/Roger.app.previous").exists());
            assert_eq!(
                std::fs::read_to_string(&opened).unwrap().trim(),
                installed.to_string_lossy()
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
