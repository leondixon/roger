use super::env::augmented_path;
use crate::hot_loader::VIEWS_DYLIB_NAME;
use anyhow::{bail, Context, Result};
use roger_core::DevBuildTarget::{self, App, Backend, Views};
use roger_core::{DevBackendState, DevBackendStatus};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const WORKSPACE_FILES: [&str; 2] = ["Cargo.toml", "Cargo.lock"];
// why: the app exchanges types of every other crate with the views, so a dylib built from changed
// ones may not fit the running app.
const VIEWS_CRATE: &str = "roger-views";
const BACKEND_CRATES: [&str; 11] = [
    "roger-backend",
    "roger-backend-models",
    "roger-creator",
    "roger-workspace",
    "roger-db",
    "roger-runtime",
    "roger-mcp",
    "roger-worker",
    "roger-coordination",
    "roger-integrations",
    "roger-sync",
];
const SHARED_CRATES: [&str; 1] = ["roger-protocol"];
const MAX_LISTED_FILES: usize = 8;
const MAX_ERROR_CHARS: usize = 240;
const DEV_BUILD_NICE: &str = "10";
const DEV_BUILD_MAX_JOBS: usize = 4;
const DEV_BUILD_JOBS_ENV: &str = "ROGER_DEV_BUILD_JOBS";
const CARGO_BUILD_JOBS_ENV: &str = "CARGO_BUILD_JOBS";
const SKIP_LINUX_BACKEND_ENV: &str = "SKIP_LINUX_BACKEND";

static LAST_LINUX_BUILD_ERROR: Mutex<Option<String>> = Mutex::new(None);
static LINUX_BUILD_NEEDS_RETRY: AtomicBool = AtomicBool::new(false);

fn set_linux_build_error(error: Option<String>) {
    let mut guard = LAST_LINUX_BUILD_ERROR
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = error;
}

fn take_linux_build_error() -> Option<String> {
    let mut guard = LAST_LINUX_BUILD_ERROR
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.take()
}

pub type SourceTimes = BTreeMap<PathBuf, SystemTime>;
pub type Change = (DevBuildTarget, String);

pub fn source_times(root: &Path) -> SourceTimes {
    let mut times = SourceTimes::new();
    let mut pending: Vec<PathBuf> = WORKSPACE_FILES.iter().map(|name| root.join(name)).collect();
    if let Ok(crates) = std::fs::read_dir(root.join("crates")) {
        for dir in crates.flatten().map(|entry| entry.path()) {
            pending.extend([dir.join("Cargo.toml"), dir.join("src")]);
        }
    }
    while let Some(path) = pending.pop() {
        // why: an editor can replace a file between listing and reading it; the next pass sees it.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                pending.extend(entries.flatten().map(|entry| entry.path()));
            }
        } else if is_source_file(&path) {
            if let Ok(modified) = meta.modified() {
                times.insert(path, modified);
            }
        }
    }
    times
}

fn is_source_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "rs" || ext == "wgsl")
        || WORKSPACE_FILES.iter().any(|name| path.ends_with(name))
}

fn targets_of(root: &Path, path: &Path) -> &'static [DevBuildTarget] {
    let Ok(in_crates) = path.strip_prefix(root.join("crates")) else {
        return &[Backend, App];
    };
    match in_crates.iter().next().and_then(|name| name.to_str()) {
        Some(name) if BACKEND_CRATES.contains(&name) => &[Backend],
        Some(name) if SHARED_CRATES.contains(&name) => &[Backend, App],
        Some(VIEWS_CRATE) => &[Views],
        _ => &[App],
    }
}

fn changes_of<'a>(root: &Path, paths: impl Iterator<Item = &'a PathBuf>) -> Vec<Change> {
    let mut changes = Vec::new();
    for path in paths {
        let Some(name) = path.file_name() else {
            continue;
        };
        let name = name.to_string_lossy();
        changes.extend(targets_of(root, path).iter().map(|target| (*target, name.to_string())));
    }
    changes
}

pub fn changes_between(root: &Path, before: &SourceTimes, after: &SourceTimes) -> Vec<Change> {
    let edited = after
        .iter()
        .filter(|(path, time)| before.get(*path) != Some(*time))
        .map(|(path, _)| path);
    let removed = before.keys().filter(|path| !after.contains_key(*path));
    changes_of(root, edited.chain(removed))
}

#[derive(Debug, Default)]
struct Part {
    changed: Vec<String>,
    in_build: Vec<String>,
    wants_build: bool,
    error: Option<String>,
}

impl Part {
    fn add(&mut self, name: String) {
        self.error = None;
        if !self.changed.contains(&name) {
            self.changed.push(name);
        }
    }

    fn start(&mut self) {
        self.wants_build = false;
        self.error = None;
        self.in_build = std::mem::take(&mut self.changed);
    }

    fn failed(&mut self, error: String) {
        let newer = std::mem::replace(&mut self.changed, std::mem::take(&mut self.in_build));
        // why: an edit made during the build is already waiting for the next one.
        let is_outdated = !newer.is_empty();
        for name in newer {
            self.add(name);
        }
        if !is_outdated {
            self.error = Some(error);
        }
    }

    fn files(&self) -> Vec<String> {
        let mut files = self.in_build.clone();
        files.extend(self.changed.iter().filter(|name| !self.in_build.contains(name)).cloned());
        files
    }
}

#[derive(Debug)]
pub struct DevProgress {
    backend: Part,
    views: Part,
    app: Part,
    busy: Option<(DevBuildTarget, DevBackendState)>,
    /// why: views share types with the app, so one older than those sources cannot take new views.
    is_app_outdated: bool,
    restart_files: Option<Vec<String>>,
    restart_app_after_backend: bool,
    last_reloaded_at: Option<u64>,
    auto_sync_enabled: bool,
    waiting_reason: Option<String>,
}

impl Default for DevProgress {
    fn default() -> Self {
        Self {
            backend: Part::default(),
            views: Part::default(),
            app: Part::default(),
            busy: None,
            is_app_outdated: false,
            restart_files: None,
            restart_app_after_backend: false,
            last_reloaded_at: None,
            auto_sync_enabled: true,
            waiting_reason: None,
        }
    }
}

impl DevProgress {
    fn part(&mut self, target: DevBuildTarget) -> &mut Part {
        match target {
            Backend => &mut self.backend,
            Views => &mut self.views,
            App => &mut self.app,
        }
    }

    pub fn auto_sync_enabled(&self) -> bool {
        self.auto_sync_enabled
    }

    pub fn set_auto_sync(&mut self, enabled: bool) {
        self.auto_sync_enabled = enabled;
        self.waiting_reason = None;
        if enabled {
            if !self.backend.changed.is_empty() {
                self.backend.wants_build = true;
            }
            if !self.app.changed.is_empty() {
                self.app.wants_build = true;
            }
            if !self.views.changed.is_empty() {
                self.views.wants_build = true;
            }
        }
    }

    pub fn set_waiting_safe_point(&mut self, reason: Option<String>) {
        if self.restart_files.is_some()
            && !self.is_backend_stale()
            && self.busy.is_none()
            && self.app.changed.is_empty()
        {
            self.waiting_reason = reason;
        } else {
            self.waiting_reason = None;
        }
    }

    pub fn status(&self) -> DevBackendStatus {
        let error = |part: &Part| part.error.is_some();
        let (target, state) = match self.busy {
            Some(busy) => busy,
            None if error(&self.app) => (App, DevBackendState::Error),
            None if error(&self.views) => (Views, DevBackendState::Error),
            None if self.auto_sync_enabled
                && self.restart_files.is_some()
                && !self.is_backend_stale()
                && self.app.changed.is_empty() =>
            {
                (App, DevBackendState::WaitingSafePoint)
            }
            None if self.restart_files.is_some() => (App, DevBackendState::Stale),
            None if error(&self.backend) => (Backend, DevBackendState::Error),
            None if self.is_backend_stale() => (Backend, DevBackendState::Stale),
            None if !self.app.changed.is_empty() => (App, DevBackendState::Stale),
            None if !self.views.changed.is_empty() => (Views, DevBackendState::Stale),
            None => (Backend, DevBackendState::Clean),
        };
        let part = match target {
            Backend => &self.backend,
            Views => &self.views,
            App => &self.app,
        };
        let is_app_ready = matches!(
            (target, state),
            (App, DevBackendState::Stale | DevBackendState::WaitingSafePoint)
        );
        let backend_also_stale =
            (target, state) == (App, DevBackendState::Stale) && self.is_backend_stale();
        let files = match &self.restart_files {
            Some(files) if is_app_ready => {
                let mut combined = files.clone();
                if backend_also_stale {
                    for name in self.backend.files() {
                        if !combined.contains(&name) {
                            combined.push(name);
                        }
                    }
                }
                combined
            }
            _ => part.files(),
        };
        DevBackendStatus {
            enabled: true,
            auto_sync_enabled: self.auto_sync_enabled,
            target,
            state,
            waiting_reason: (state == DevBackendState::WaitingSafePoint)
                .then(|| self.waiting_reason.clone())
                .flatten(),
            changed_files: files.into_iter().take(MAX_LISTED_FILES).collect(),
            error: part.error.clone(),
            last_reloaded_at: self.last_reloaded_at,
            backend_also_stale,
        }
    }

    pub fn is_backend_stale(&self) -> bool {
        !self.backend.changed.is_empty()
    }

    pub fn has_newer_backend_edits(&self) -> bool {
        !self.backend.changed.is_empty()
    }

    pub fn stale_backend_files(&self) -> Vec<String> {
        self.backend.files()
    }

    pub fn files_changed(&mut self, changes: Vec<Change>) {
        let auto_sync = self.auto_sync_enabled;
        for (target, name) in changes {
            self.is_app_outdated |= target == App;
            let part = self.part(target);
            part.add(name);
            if auto_sync {
                part.wants_build = true;
            }
        }
        if !self.can_auto_restart_app() {
            self.waiting_reason = None;
        }
    }

    pub fn request_build(&mut self, target: DevBuildTarget) {
        self.part(target).wants_build = true;
    }

    pub fn coalesce_backend(&mut self) {
        let prev = self.finish(Backend);
        for name in prev {
            self.backend.add(name);
        }
        self.backend.wants_build = true;
    }

    pub fn request_restart_with_backend(&mut self) {
        self.restart_app_after_backend = true;
        self.backend.wants_build = true;
    }

    pub fn take_pending_app_restart(&mut self) -> bool {
        std::mem::take(&mut self.restart_app_after_backend)
    }

    pub fn can_restart_app(&self) -> bool {
        let status = self.status();
        self.restart_files.is_some()
            && self.app.changed.is_empty()
            && matches!(
                (status.target, status.state),
                (App, DevBackendState::Stale | DevBackendState::WaitingSafePoint)
            )
    }

    pub fn can_auto_restart_app(&self) -> bool {
        self.auto_sync_enabled
            && self.restart_files.is_some()
            && !self.is_backend_stale()
            && self.busy.is_none()
            && self.app.changed.is_empty()
            && self.views.changed.is_empty()
    }

    /// why: nothing is due while a build runs or during a restart.
    pub fn next_build(&mut self) -> Option<DevBuildTarget> {
        if self.busy.is_some() {
            return None;
        }
        let target = if self.backend.wants_build {
            Backend
        } else if self.app.wants_build || (self.is_app_outdated && self.views.wants_build) {
            // why: the app links the views too, and a dylib that no longer fits must not be loaded.
            for name in std::mem::take(&mut self.views).files() {
                self.app.add(name);
            }
            App
        } else if self.views.wants_build {
            Views
        } else {
            return None;
        };
        self.waiting_reason = None;
        self.part(target).start();
        self.busy = Some((target, DevBackendState::Building));
        Some(target)
    }

    pub fn reloading_backend(&mut self) {
        self.waiting_reason = None;
        self.busy = Some((Backend, DevBackendState::Reloading));
    }

    pub fn restarting_app(&mut self) {
        self.waiting_reason = None;
        self.restart_app_after_backend = false;
        self.busy = Some((App, DevBackendState::Reloading));
    }

    pub fn failed(&mut self, target: DevBuildTarget, error: String) {
        self.waiting_reason = None;
        self.busy = None;
        if target == Backend {
            self.restart_app_after_backend = false;
            let _ = take_linux_build_error();
        }
        self.part(target).failed(error);
    }

    pub fn backend_reloaded(&mut self) {
        self.backend_reloaded_with_warning(take_linux_build_error());
    }

    fn backend_reloaded_with_warning(&mut self, warning: Option<String>) {
        self.finish(Backend);
        self.last_reloaded_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        if let Some(error) = warning {
            // why: a Linux cross-build failure must not block the macOS restart, but still needs
            // to be surfaced in the dev reload status.
            self.backend.error = Some(error);
        }
    }

    pub fn views_built(&mut self) {
        self.finish(Views);
    }

    pub fn app_built(&mut self) {
        let files = self.finish(App);
        let restart = self.restart_files.get_or_insert_default();
        for name in files {
            if !restart.contains(&name) {
                restart.push(name);
            }
        }
    }

    pub fn app_is_current(&mut self) {
        self.waiting_reason = None;
        self.finish(App);
        self.is_app_outdated = self.app.wants_build;
    }

    fn finish(&mut self, target: DevBuildTarget) -> Vec<String> {
        self.busy = None;
        std::mem::take(&mut self.part(target).in_build)
    }
}

pub enum Built {
    Backend,
    BackendIsCurrent,
    Views,
    /// why: the app's sources changed too, so the running app is not given this dylib.
    ViewsNeedNewApp(Vec<Change>),
    App,
    AppIsCurrent(SourceTimes),
}

#[derive(Clone)]
pub struct DevBuild {
    root: PathBuf,
    home: PathBuf,
    exe: PathBuf,
    exe_built_at: SystemTime,
    backend_binary: Option<PathBuf>,
    backend_built_at: Option<SystemTime>,
    pub sources: SourceTimes,
    pub views_dylib: PathBuf,
}

impl DevBuild {
    pub fn of_running_app(
        root: PathBuf,
        home: PathBuf,
        backend_binary: Option<PathBuf>,
    ) -> Result<Self> {
        let exe = std::env::current_exe().context("failed to locate the running app")?;
        // why: cargo writes its own output file even when the result does not fit the running app.
        let views_dylib = std::env::temp_dir().join(format!(
            "roger_views_dev_{}_{VIEWS_DYLIB_NAME}",
            std::process::id()
        ));
        if views_dylib.exists() {
            std::fs::remove_file(&views_dylib)
                .with_context(|| format!("failed to remove {}", views_dylib.display()))?;
        }
        let backend_built_at = backend_binary
            .as_deref()
            .and_then(|p| modified(p).ok());
        Ok(Self {
            exe_built_at: modified(&exe)?,
            backend_binary,
            backend_built_at,
            sources: source_times(&root),
            root,
            home,
            exe,
            views_dylib,
        })
    }

    pub fn app_exe_mtime_nanos(&self) -> Option<u128> {
        self.exe_built_at
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_nanos())
    }

    pub fn mark_backend_reloaded(&mut self) {
        self.backend_built_at = self
            .backend_binary
            .as_deref()
            .and_then(|p| modified(p).ok());
    }

    /// why: covers edits made after the build and before the app was watching.
    pub fn changes_since_build(&self) -> Vec<Change> {
        let backend_built_at = self.backend_built_at.unwrap_or(self.exe_built_at);
        let mut changes = Vec::new();
        for (path, time) in &self.sources {
            // why: cargo compares manifests by content, so a newer one alone means nothing.
            if !path.extension().is_some_and(|ext| ext == "rs") {
                continue;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            let name = name.to_string_lossy();
            for target in targets_of(&self.root, path) {
                let built_at = match target {
                    Backend => backend_built_at,
                    Views | App => self.exe_built_at,
                };
                if *time > built_at {
                    changes.push((*target, name.to_string()));
                }
            }
        }
        changes
    }

    pub async fn build(&self, target: DevBuildTarget) -> Result<Built> {
        match target {
            Backend => {
                set_linux_build_error(None);
                let retry_linux_build = LINUX_BUILD_NEEDS_RETRY.load(Ordering::Acquire);
                let profile_dir = self.exe.parent().context("the app has no folder")?;
                let built_binary = if !build_profile_args(profile_dir).is_empty() {
                    profile_dir.join("roger-backend")
                } else {
                    self.root.join("target/debug/roger-backend")
                };
                let before_backend = self
                    .backend_binary
                    .as_deref()
                    .and_then(|p| modified(p).ok());
                let before_built = modified(&built_binary).ok();
                if !build_profile_args(profile_dir).is_empty() {
                    self.build_beside_app("roger-backend").await?;
                } else {
                    cargo_build(&self.root, &self.home, "roger-backend", &[]).await?;
                }
                let after_backend = self
                    .backend_binary
                    .as_deref()
                    .and_then(|p| modified(p).ok());
                let after_built = modified(&built_binary).ok();
                let changed = before_backend != after_backend || before_built != after_built;
                if changed || retry_linux_build {
                    if let Err(err) = self.build_linux_backend().await {
                        let message = format_linux_build_error(&err);
                        eprintln!("[dev-build] {message}");
                        set_linux_build_error(Some(message));
                        LINUX_BUILD_NEEDS_RETRY.store(true, Ordering::Release);
                    } else {
                        LINUX_BUILD_NEEDS_RETRY.store(false, Ordering::Release);
                    }
                }
                if changed {
                    Ok(Built::Backend)
                } else {
                    Ok(Built::BackendIsCurrent)
                }
            }
            Views => self.build_views().await,
            App => {
                let sources = source_times(&self.root);
                self.build_beside_app("roger-app").await?;
                Ok(if modified(&self.exe)? == self.exe_built_at {
                    Built::AppIsCurrent(sources)
                } else {
                    Built::App
                })
            }
        }
    }

    async fn build_views(&self) -> Result<Built> {
        self.build_views_cdylib().await?;
        let root = self.root.clone();
        let prev_sources = self.sources.clone();
        let built = self.exe.with_file_name(VIEWS_DYLIB_NAME);
        let views_dylib = self.views_dylib.clone();
        tokio::task::spawn_blocking(move || -> Result<Built> {
            let mut changes = changes_between(&root, &prev_sources, &source_times(&root));
            changes.retain(|(target, _)| *target == App);
            if !changes.is_empty() {
                return Ok(Built::ViewsNeedNewApp(changes));
            }
            let partial = views_dylib.with_extension("partial");
            std::fs::copy(&built, &partial)
                .and_then(|_| std::fs::rename(&partial, &views_dylib))
                .with_context(|| format!("failed to hand over {}", built.display()))?;
            Ok(Built::Views)
        })
        .await
        .context("views staging task failed")?
    }

    async fn build_views_cdylib(&self) -> Result<()> {
        let profile_dir = self.exe.parent().context("the app has no folder")?;
        let target_dir = profile_dir.parent().context("the app is not in a target folder")?;
        let target_dir = target_dir.to_str().context("the target folder is not UTF-8")?;
        let mut args = vec![
            "rustc",
            "-p",
            VIEWS_CRATE,
            "--lib",
            "--crate-type",
            "cdylib",
            "--target-dir",
            target_dir,
        ];
        args.extend(build_profile_args(profile_dir));
        cargo_run(&self.root, &self.home, &args).await
    }

    async fn build_beside_app(&self, package: &str) -> Result<()> {
        let profile_dir = self.exe.parent().context("the app has no folder")?;
        let target_dir = profile_dir.parent().context("the app is not in a target folder")?;
        let target_dir = target_dir.to_str().context("the target folder is not UTF-8")?;
        let mut args = vec!["--target-dir", target_dir];
        args.extend(build_profile_args(profile_dir));
        cargo_build(&self.root, &self.home, package, &args).await
    }

    async fn build_linux_backend(&self) -> Result<()> {
        let skip_env = std::env::var(SKIP_LINUX_BACKEND_ENV).ok();
        if !should_run_linux_cross_build(cfg!(target_os = "macos"), skip_env.as_deref()) {
            return Ok(());
        }
        let script = self.root.join("scripts/build-linux-backend.sh");
        if !script.is_file() {
            return Ok(());
        }
        let cargo_target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
        let layout = linux_build_layout(&self.root, &self.exe, cargo_target_dir.as_deref())?;
        let mut path = augmented_path(&self.home, std::env::var_os("PATH"));
        // why: apps opened from Finder lack this folder, and it goes last so the build-slot
        // cargo still wins.
        path.push(":");
        path.push(self.home.join(".cargo/bin"));
        let mut command = low_priority_cargo_command(Path::new("/bin/sh"));
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            if text.starts_with("CARGO_PKG_") || text.starts_with("CARGO_MANIFEST_") {
                command.env_remove(name);
            }
        }
        let jobs = resolve_dev_build_jobs();
        let mut child = command
            .arg(&script)
            .arg("--out-dir")
            .arg(&layout.backends_dir)
            .arg("--mac-binary")
            .arg(&layout.mac_binary)
            .arg("--profile")
            .arg(layout.profile)
            .arg("--target-dir")
            .arg(&layout.target_dir)
            .current_dir(&self.root)
            .env("PATH", path)
            .env(CARGO_BUILD_JOBS_ENV, jobs.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("failed to run scripts/build-linux-backend.sh")?;
        let stderr = child.stderr.take().context("linux build script has no stderr")?;
        let mut lines = BufReader::new(stderr).lines();
        let mut output = Vec::new();
        while let Some(line) = lines
            .next_line()
            .await
            .context("failed to read linux build output")?
        {
            eprintln!("[dev-build][linux] {line}");
            output.push(line);
        }
        let status = child
            .wait()
            .await
            .context("failed to wait for scripts/build-linux-backend.sh")?;
        if !status.success() {
            bail!(
                linux_build_error_summary(&output)
                    .unwrap_or_else(|| format!("build-linux-backend.sh stopped with {status}"))
            );
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct LinuxBuildLayout {
    target_dir: PathBuf,
    backends_dir: PathBuf,
    mac_binary: PathBuf,
    profile: &'static str,
}

fn linux_build_layout(
    root: &Path,
    exe: &Path,
    cargo_target_dir: Option<&Path>,
) -> Result<LinuxBuildLayout> {
    let profile_dir = exe.parent().context("the app has no folder")?;
    if !build_profile_args(profile_dir).is_empty() {
        let target_dir = profile_dir
            .parent()
            .context("the app is not in a target folder")?
            .to_path_buf();
        let profile = match profile_dir.file_name().and_then(|n| n.to_str()) {
            Some("release") => "release",
            _ => "dev",
        };
        return Ok(LinuxBuildLayout {
            target_dir,
            backends_dir: profile_dir.join("backends"),
            mac_binary: profile_dir.join("roger-backend"),
            profile,
        });
    }
    let target_dir = cargo_target_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.join("target"));
    let debug_dir = target_dir.join("debug");
    Ok(LinuxBuildLayout {
        target_dir,
        backends_dir: debug_dir.join("backends"),
        mac_binary: debug_dir.join("roger-backend"),
        profile: "dev",
    })
}

fn should_run_linux_cross_build(is_macos: bool, skip_env: Option<&str>) -> bool {
    is_macos && skip_env != Some("1")
}

fn linux_build_error_summary(lines: &[String]) -> Option<String> {
    let trimmed: Vec<&str> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(missing) = trimmed
        .iter()
        .find(|l| l.starts_with("Missing Linux cross-build prerequisites:"))
    {
        let install = trimmed.last().filter(|last| *last != missing);
        let summary = match install {
            Some(cmd) => format!("{missing} — {cmd}"),
            None => (*missing).to_string(),
        };
        return Some(summary.chars().take(MAX_ERROR_CHARS).collect());
    }
    cargo_error_summary(lines)
}

fn format_linux_build_error(err: &anyhow::Error) -> String {
    let message = format!("Linux backend cross-build failed: {err:#}");
    message.chars().take(MAX_ERROR_CHARS).collect()
}

fn build_profile_args(profile_dir: &Path) -> Vec<&str> {
    match profile_dir.file_name().and_then(|n| n.to_str()) {
        Some("release") => vec!["--release"],
        Some("dev-fast") => vec!["--profile", "dev-fast"],
        _ => Vec::new(),
    }
}

fn modified(path: &Path) -> Result<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .with_context(|| format!("failed to read {}", path.display()))
}

async fn cargo_build(root: &Path, home: &Path, package: &str, args: &[&str]) -> Result<()> {
    let mut full_args = vec!["build", "-p", package];
    full_args.extend_from_slice(args);
    cargo_run(root, home, &full_args).await
}

fn dev_build_jobs(
    cpus: usize,
    override_jobs: Option<usize>,
    inherited_jobs: Option<usize>,
) -> usize {
    if let Some(jobs) = override_jobs.filter(|&n| n > 0) {
        return jobs;
    }
    let cap = (cpus / 2).clamp(1, DEV_BUILD_MAX_JOBS);
    match inherited_jobs.filter(|&n| n > 0) {
        Some(inherited) => inherited.min(cap),
        None => cap,
    }
}

fn parse_env_jobs(name: &str) -> Option<usize> {
    std::env::var(name).ok()?.trim().parse::<usize>().ok()
}

fn resolve_dev_build_jobs() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(2);
    dev_build_jobs(
        cpus,
        parse_env_jobs(DEV_BUILD_JOBS_ENV),
        parse_env_jobs(CARGO_BUILD_JOBS_ENV),
    )
}

fn low_priority_cargo_command(cargo: &Path) -> Command {
    // why: absolute wrapper paths keep posix_spawn (no fork in a multi-threaded AppKit process)
    // while lowering QoS and nice priority so background rebuilds do not starve the UI or Metal.
    #[cfg(target_os = "macos")]
    {
        let taskpolicy = Path::new("/usr/sbin/taskpolicy");
        let nice = Path::new("/usr/bin/nice");
        if taskpolicy.is_file() && nice.is_file() {
            let mut command = Command::new(taskpolicy);
            command
                .args(["-c", "utility", "/usr/bin/nice", "-n", DEV_BUILD_NICE])
                .arg(cargo);
            return command;
        }
        if taskpolicy.is_file() {
            let mut command = Command::new(taskpolicy);
            command.args(["-c", "utility"]).arg(cargo);
            return command;
        }
        if nice.is_file() {
            let mut command = Command::new(nice);
            command.args(["-n", DEV_BUILD_NICE]).arg(cargo);
            return command;
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let nice = Path::new("/usr/bin/nice");
        if nice.is_file() {
            let mut command = Command::new(nice);
            command.args(["-n", DEV_BUILD_NICE]).arg(cargo);
            return command;
        }
    }
    Command::new(cargo)
}

async fn cargo_run(root: &Path, home: &Path, args: &[&str]) -> Result<()> {
    let path = augmented_path(home, std::env::var_os("PATH"));
    // why: a bare name together with a changed PATH makes the standard library fork, and macOS can
    // kill a child forked from a process with this many threads before it runs cargo.
    let cargo = std::env::split_paths(&path)
        .map(|dir| dir.join("cargo"))
        .find(|cargo| cargo.is_file())
        .context("cargo was not found")?;
    let mut command = low_priority_cargo_command(&cargo);
    // why: `cargo run` sets these for this app, and build scripts that watch them would run again.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("CARGO_PKG_") || text.starts_with("CARGO_MANIFEST_") {
            command.env_remove(name);
        }
    }
    let jobs = resolve_dev_build_jobs();
    let mut child = command
        .args(args)
        .current_dir(root)
        .env("PATH", path)
        .env(CARGO_BUILD_JOBS_ENV, jobs.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("failed to run cargo")?;
    let stderr = child.stderr.take().context("cargo has no stderr")?;
    let mut lines = BufReader::new(stderr).lines();
    let mut output = Vec::new();
    while let Some(line) = lines.next_line().await.context("failed to read cargo output")? {
        eprintln!("[dev-build] {line}");
        output.push(line);
    }
    let status = child.wait().await.context("failed to wait for cargo")?;
    if !status.success() {
        bail!(cargo_error_summary(&output).unwrap_or_else(|| format!("cargo stopped with {status}")));
    }
    Ok(())
}

fn cargo_error_summary(lines: &[String]) -> Option<String> {
    let lines: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let first_error = lines
        .iter()
        .position(|l| l.starts_with("error:") || l.starts_with("error["));
    let summary = match first_error {
        Some(at) => match lines.get(at + 1).and_then(|l| l.strip_prefix("--> ")) {
            Some(place) => format!("{} ({place})", lines[at]),
            None => lines[at].to_string(),
        },
        None => lines.last()?.to_string(),
    };
    Some(summary.chars().take(MAX_ERROR_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn sorts_changed_sources_by_what_they_are_built_into() {
        let root = std::env::temp_dir().join(format!("roger_app_watch_{}", std::process::id()));
        let crates = root.join("crates");
        write(&root.join("Cargo.lock"));
        write(&crates.join("roger-backend/src/main.rs"));
        write(&crates.join("roger-backend/src/gone.rs"));
        write(&crates.join("roger-views/src/view.rs"));
        let before = source_times(&root);
        assert_eq!(before.len(), 4);
        assert!(changes_between(&root, &before, &source_times(&root)).is_empty());

        write(&crates.join("roger-backend/src/http/new.rs"));
        write(&crates.join("roger-db/src/chats.rs"));
        write(&crates.join("roger-runtime/src/acp.rs"));
        write(&crates.join("roger-integrations/src/slack.rs"));
        write(&crates.join("roger-workspace/src/diff.rs"));
        write(&crates.join("roger-creator/src/video.rs"));
        write(&crates.join("roger-backend-models/src/models.rs"));
        write(&crates.join("roger-sync/src/sync.rs"));
        write(&crates.join("roger-protocol/src/events.rs"));
        write(&crates.join("roger-backend/src/notes.md"));
        write(&crates.join("roger-state/src/state.rs"));
        write(&crates.join("roger-gpu/src/ui.wgsl"));
        std::fs::remove_file(crates.join("roger-backend/src/gone.rs")).unwrap();
        for edited in ["Cargo.lock", "crates/roger-views/src/view.rs"] {
            std::fs::File::options()
                .write(true)
                .open(root.join(edited))
                .unwrap()
                .set_modified(UNIX_EPOCH)
                .unwrap();
        }
        let mut changes = changes_between(&root, &before, &source_times(&root));
        std::fs::remove_dir_all(&root).unwrap();
        changes.sort_by(|a, b| a.1.cmp(&b.1).then((a.0 == App).cmp(&(b.0 == App))));
        let expected = [
            (Backend, "Cargo.lock"),
            (App, "Cargo.lock"),
            (Backend, "acp.rs"),
            (Backend, "chats.rs"),
            (Backend, "diff.rs"),
            (Backend, "events.rs"),
            (App, "events.rs"),
            (Backend, "gone.rs"),
            (Backend, "models.rs"),
            (Backend, "new.rs"),
            (Backend, "slack.rs"),
            (App, "state.rs"),
            (Backend, "sync.rs"),
            (App, "ui.wgsl"),
            (Backend, "video.rs"),
            (Views, "view.rs"),
        ];
        assert_eq!(changes, expected.map(|(target, name)| (target, name.to_string())));
    }

    fn edit(dev: &mut DevProgress, target: DevBuildTarget, name: &str) {
        dev.files_changed(vec![(target, name.to_string())]);
    }

    fn shown(dev: &DevProgress) -> (DevBuildTarget, DevBackendState) {
        let status = dev.status();
        (status.target, status.state)
    }

    #[test]
    fn the_backend_is_built_on_request_when_auto_sync_is_paused_and_stays_stale_after_edits_during_the_build() {
        let mut dev = DevProgress::default();
        dev.set_auto_sync(false);
        edit(&mut dev, Backend, "a.rs");
        edit(&mut dev, Backend, "a.rs");
        assert_eq!(dev.next_build(), None);
        assert_eq!(shown(&dev), (Backend, DevBackendState::Stale));
        assert_eq!(dev.status().changed_files, ["a.rs"]);

        dev.request_build(Backend);
        assert_eq!(dev.next_build(), Some(Backend));
        edit(&mut dev, Backend, "b.rs");
        assert_eq!(shown(&dev), (Backend, DevBackendState::Building));
        dev.reloading_backend();
        dev.backend_reloaded();
        assert_eq!(dev.next_build(), None);
        assert_eq!(shown(&dev), (Backend, DevBackendState::Stale));
        assert_eq!(dev.status().changed_files, ["b.rs"]);

        dev.request_build(Backend);
        dev.next_build();
        dev.backend_reloaded();
        assert_eq!(shown(&dev), (Backend, DevBackendState::Clean));
    }

    #[test]
    fn auto_sync_builds_backend_before_app_and_waits_for_safe_point() {
        let mut dev = DevProgress::default();
        assert!(dev.auto_sync_enabled());
        edit(&mut dev, App, "state.rs");
        edit(&mut dev, Backend, "chats.rs");

        assert_eq!(dev.next_build(), Some(Backend));
        assert_eq!(shown(&dev), (Backend, DevBackendState::Building));
        dev.reloading_backend();
        dev.backend_reloaded();

        assert_eq!(dev.next_build(), Some(App));
        assert_eq!(shown(&dev), (App, DevBackendState::Building));
        dev.app_built();
        assert_eq!(dev.next_build(), None);
        assert!(dev.can_auto_restart_app());
        assert!(dev.can_restart_app());
        assert_eq!(shown(&dev), (App, DevBackendState::WaitingSafePoint));

        dev.set_waiting_safe_point(Some("Active IME composition".into()));
        let status = dev.status();
        assert_eq!(status.state, DevBackendState::WaitingSafePoint);
        assert_eq!(
            status.waiting_reason.as_deref(),
            Some("Active IME composition")
        );
        assert!(status.auto_sync_enabled);
    }

    #[test]
    fn backend_coalescing_rebuilds_when_newer_edits_arrive_during_build() {
        let mut dev = DevProgress::default();
        edit(&mut dev, Backend, "a.rs");
        assert_eq!(dev.next_build(), Some(Backend));
        assert!(!dev.has_newer_backend_edits());

        edit(&mut dev, Backend, "b.rs");
        assert!(dev.has_newer_backend_edits());
        dev.coalesce_backend();
        assert_eq!(dev.next_build(), Some(Backend));
        assert!(!dev.has_newer_backend_edits());
        assert_eq!(dev.status().changed_files, ["b.rs", "a.rs"]);

        dev.reloading_backend();
        dev.backend_reloaded();
        assert_eq!(shown(&dev), (Backend, DevBackendState::Clean));
    }

    #[test]
    fn pause_and_resume_auto_sync_toggles_scheduling_and_waiting_state() {
        let mut dev = DevProgress::default();
        dev.set_auto_sync(false);
        assert!(!dev.status().auto_sync_enabled);

        edit(&mut dev, Backend, "chats.rs");
        edit(&mut dev, App, "state.rs");
        assert_eq!(dev.next_build(), None);
        assert!(!dev.can_auto_restart_app());

        dev.set_auto_sync(true);
        assert!(dev.status().auto_sync_enabled);
        assert_eq!(dev.next_build(), Some(Backend));
        dev.backend_reloaded();
        assert_eq!(dev.next_build(), Some(App));
        dev.app_built();
        dev.set_waiting_safe_point(Some("Dragging".into()));
        assert_eq!(shown(&dev), (App, DevBackendState::WaitingSafePoint));

        dev.set_auto_sync(false);
        let paused = dev.status();
        assert_eq!((paused.target, paused.state), (App, DevBackendState::Stale));
        assert_eq!(paused.waiting_reason, None);
        assert!(!dev.can_auto_restart_app());
        assert!(dev.can_restart_app());
    }

    #[test]
    fn views_are_built_one_at_a_time_and_again_after_edits_during_the_build() {
        let mut dev = DevProgress::default();
        edit(&mut dev, Views, "a.rs");
        assert_eq!(dev.next_build(), Some(Views));
        edit(&mut dev, Views, "a.rs");
        assert_eq!(dev.next_build(), None);
        dev.failed(Views, "half an edit".into());
        assert_eq!(dev.status().error, None);
        assert_eq!(dev.next_build(), Some(Views));
        dev.failed(Views, "error: no".into());
        assert_eq!(dev.next_build(), None);
        assert_eq!(shown(&dev), (Views, DevBackendState::Error));
        assert_eq!(dev.status().error.as_deref(), Some("error: no"));

        dev.request_build(Views);
        assert_eq!(dev.next_build(), Some(Views));
        dev.views_built();
        assert_eq!(shown(&dev), (Backend, DevBackendState::Clean));
    }

    #[test]
    fn views_are_only_built_into_the_app_once_the_running_one_is_outdated() {
        let mut dev = DevProgress::default();
        dev.set_auto_sync(false);
        edit(&mut dev, Backend, "backend.rs");
        dev.set_auto_sync(true);
        edit(&mut dev, Views, "view.rs");
        edit(&mut dev, App, "state.rs");
        assert_eq!(dev.next_build(), Some(Backend));
        dev.backend_reloaded();
        assert_eq!(dev.next_build(), Some(App));
        assert_eq!(dev.status().changed_files, ["state.rs", "view.rs"]);
        dev.app_built();
        assert_eq!(dev.next_build(), None);
        assert!(dev.can_restart_app());

        edit(&mut dev, Views, "other.rs");
        assert_eq!(dev.next_build(), Some(App));
        assert!(!dev.can_restart_app());
        dev.failed(App, "error: no".into());
        assert_eq!(shown(&dev), (App, DevBackendState::Error));
        edit(&mut dev, Views, "other.rs");
        assert_eq!(dev.next_build(), Some(App));
        dev.app_built();
        assert_eq!(shown(&dev), (App, DevBackendState::WaitingSafePoint));

        dev.set_auto_sync(false);
        edit(&mut dev, Backend, "backend.rs");
        assert!(dev.status().backend_also_stale);
        assert_eq!(
            dev.status().changed_files,
            ["state.rs", "view.rs", "other.rs", "backend.rs"]
        );

        dev.restarting_app();
        edit(&mut dev, Views, "late.rs");
        assert_eq!(dev.next_build(), None);
        assert_eq!(dev.stale_backend_files(), ["backend.rs"]);
    }

    #[test]
    fn a_build_that_changes_nothing_needs_no_restart() {
        let mut dev = DevProgress::default();
        edit(&mut dev, App, "state.rs");
        dev.next_build();
        dev.app_is_current();
        assert_eq!(shown(&dev), (Backend, DevBackendState::Clean));
        edit(&mut dev, Views, "view.rs");
        assert_eq!(dev.next_build(), Some(Views));
    }

    #[test]
    fn restarting_when_both_app_and_backend_are_stale_reloads_backend_first() {
        let mut dev = DevProgress::default();
        dev.set_auto_sync(false);
        edit(&mut dev, Backend, "chats.rs");
        edit(&mut dev, App, "state.rs");
        dev.request_build(App);
        assert_eq!(dev.next_build(), Some(App));
        dev.app_built();
        assert!(dev.can_restart_app());
        assert!(dev.is_backend_stale());

        let status = dev.status();
        assert_eq!((status.target, status.state), (App, DevBackendState::Stale));
        assert!(status.backend_also_stale);
        assert_eq!(status.changed_files, ["state.rs", "chats.rs"]);
        let display = roger_core::derive_dev_backend_update_display(Some(&status)).unwrap();
        assert_eq!(display.label, "Restart app & backend");

        dev.request_restart_with_backend();
        assert_eq!(dev.next_build(), Some(Backend));
        assert_eq!(shown(&dev), (Backend, DevBackendState::Building));

        dev.reloading_backend();
        dev.backend_reloaded();
        assert!(!dev.is_backend_stale());
        assert!(dev.can_restart_app());
        assert!(dev.take_pending_app_restart());
        assert!(!dev.take_pending_app_restart());
        dev.restarting_app();
        assert_eq!(shown(&dev), (App, DevBackendState::Reloading));
        assert!(dev.stale_backend_files().is_empty());
    }

    #[test]
    fn backend_build_failure_clears_pending_app_restart() {
        let mut dev = DevProgress::default();
        dev.set_auto_sync(false);
        edit(&mut dev, Backend, "chats.rs");
        edit(&mut dev, App, "state.rs");
        dev.request_build(App);
        dev.next_build();
        dev.app_built();
        dev.request_restart_with_backend();
        assert_eq!(dev.next_build(), Some(Backend));
        dev.failed(Backend, "error: broken".into());
        assert!(!dev.take_pending_app_restart());
    }

    #[test]
    fn summarises_the_first_compiler_error() {
        let lines = |raw: &str| raw.lines().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(
            cargo_error_summary(&lines(
                "warning: unused\nerror[E0425]: cannot find value `x`\n  --> src/a.rs:1:2\nerror: could not compile"
            ))
            .as_deref(),
            Some("error[E0425]: cannot find value `x` (src/a.rs:1:2)")
        );
        assert_eq!(
            cargo_error_summary(&lines("linker died\n\n")).as_deref(),
            Some("linker died")
        );
        assert_eq!(cargo_error_summary(&[]), None);
    }

    #[test]
    fn matches_cargo_profile_args_to_the_running_binary_folder() {
        assert_eq!(build_profile_args(Path::new("/src/target/debug")), Vec::<&str>::new());
        assert_eq!(build_profile_args(Path::new("/src/target/debug/deps")), Vec::<&str>::new());
        assert_eq!(build_profile_args(Path::new("/src/target/nextest/out")), Vec::<&str>::new());
        assert_eq!(build_profile_args(Path::new("/src/target/release")), vec!["--release"]);
        assert_eq!(
            build_profile_args(Path::new("/src/target/dev-fast")),
            vec!["--profile", "dev-fast"]
        );
    }

    #[test]
    fn caps_dev_build_jobs_to_keep_ui_headroom() {
        assert_eq!(dev_build_jobs(1, None, None), 1);
        assert_eq!(dev_build_jobs(2, None, None), 1);
        assert_eq!(dev_build_jobs(4, None, None), 2);
        assert_eq!(dev_build_jobs(8, None, None), 4);
        assert_eq!(dev_build_jobs(18, None, None), 4);
        assert_eq!(dev_build_jobs(18, None, Some(2)), 2);
        assert_eq!(dev_build_jobs(18, None, Some(12)), 4);
        assert_eq!(dev_build_jobs(18, Some(6), Some(2)), 6);
        assert_eq!(dev_build_jobs(18, Some(0), None), 4);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn low_priority_command_forwards_args_and_raises_niceness() {
        let output = low_priority_cargo_command(Path::new("/bin/sh"))
            .args(["-c", "printf '%s|' \"$@\"; ps -o nice= -p $$", "--", "-p", "roger-views"])
            .output()
            .await
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let (forwarded, nice_raw) = stdout.rsplit_once('|').unwrap();
        assert_eq!(forwarded, "-p|roger-views");
        let nice: i32 = nice_raw.trim().parse().unwrap();
        assert!(nice >= 10, "expected niceness >= 10, got {nice}");
    }

    #[test]
    fn maps_linux_build_layout_for_each_profile() {
        let root = Path::new("/src");
        assert_eq!(
            linux_build_layout(root, Path::new("/src/target/release/roger-app"), None).unwrap(),
            LinuxBuildLayout {
                target_dir: PathBuf::from("/src/target"),
                backends_dir: PathBuf::from("/src/target/release/backends"),
                mac_binary: PathBuf::from("/src/target/release/roger-backend"),
                profile: "release",
            }
        );
        assert_eq!(
            linux_build_layout(root, Path::new("/src/target/dev-fast/roger-app"), None).unwrap(),
            LinuxBuildLayout {
                target_dir: PathBuf::from("/src/target"),
                backends_dir: PathBuf::from("/src/target/dev-fast/backends"),
                mac_binary: PathBuf::from("/src/target/dev-fast/roger-backend"),
                profile: "dev",
            }
        );
        assert_eq!(
            linux_build_layout(root, Path::new("/src/target/debug/roger-app"), None).unwrap(),
            LinuxBuildLayout {
                target_dir: PathBuf::from("/src/target"),
                backends_dir: PathBuf::from("/src/target/debug/backends"),
                mac_binary: PathBuf::from("/src/target/debug/roger-backend"),
                profile: "dev",
            }
        );
        assert_eq!(
            linux_build_layout(
                root,
                Path::new("/src/target/debug/roger-app"),
                Some(Path::new("/custom/target")),
            )
            .unwrap(),
            LinuxBuildLayout {
                target_dir: PathBuf::from("/custom/target"),
                backends_dir: PathBuf::from("/custom/target/debug/backends"),
                mac_binary: PathBuf::from("/custom/target/debug/roger-backend"),
                profile: "dev",
            }
        );
    }

    #[test]
    fn linux_cross_build_failure_surfaces_after_backend_reload() {
        let mut dev = DevProgress::default();
        edit(&mut dev, Backend, "chats.rs");
        dev.request_build(Backend);
        assert_eq!(dev.next_build(), Some(Backend));
        dev.reloading_backend();
        dev.backend_reloaded_with_warning(Some(
            "Linux backend cross-build failed: Missing Linux cross-build prerequisites: zig".into(),
        ));
        let status = dev.status();
        assert!(status.last_reloaded_at.is_some());
        assert_eq!((status.target, status.state), (Backend, DevBackendState::Error));
        assert!(status
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Linux backend cross-build failed")));
    }

    #[test]
    fn linux_cross_build_only_runs_on_macos_unless_skipped() {
        assert!(should_run_linux_cross_build(true, None));
        assert!(should_run_linux_cross_build(true, Some("0")));
        assert!(!should_run_linux_cross_build(true, Some("1")));
        assert!(!should_run_linux_cross_build(false, None));
    }

    #[test]
    fn linux_build_error_summary_keeps_missing_prerequisites_and_install_command() {
        let lines: Vec<String> = [
            "Missing Linux cross-build prerequisites: zig cargo-zigbuild",
            "Install them with:",
            "  brew install zig && cargo install cargo-zigbuild && rustup target add x86_64-unknown-linux-gnu",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let summary = linux_build_error_summary(&lines).unwrap();
        assert!(summary.contains("Missing Linux cross-build prerequisites: zig cargo-zigbuild"));
        assert!(summary.contains("brew install zig"));
    }
}
