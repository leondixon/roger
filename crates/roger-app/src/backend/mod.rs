//! why: a backend that was already running is used as it is and never stopped.

mod crash_reports;
mod dev_reload;
mod env;
mod process;
#[cfg(test)]
mod tests;

pub use env::{backend_binary_candidates, bundle_resources_dir, repo_root};

use anyhow::{anyhow, bail, Context, Result};
use crash_reports::{AppPanic, BackendLog, CrashReport};
use dev_reload::{Built, Change, DevBuild, DevProgress, SourceTimes};
use env::augmented_path;
use reqwest::StatusCode;
use process::{Handover, ReceivedHandover, RestartGuard, Running};
use roger_core::{DevBackendStatus, DevBuildTarget};
use roger_state::{AppState, WakeCallback};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

const MAX_RESTARTS: u32 = 3;
/// why: crashes this far apart are separate problems, not one that restarting cannot fix.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);
const RESTART_DELAY: Duration = Duration::from_millis(500);
const START_TIMEOUT: Duration = Duration::from_secs(9);
const HEALTH_TIMEOUT: Duration = Duration::from_millis(250);
const POLL_DELAYS_MS: [u64; 6] = [10, 15, 20, 30, 40, 50];
const QUIT_GRACE: Duration = Duration::from_secs(2);
const RELOAD_GRACE: Duration = Duration::from_secs(3);
const PREPARE_RELOAD_TIMEOUT: Duration = Duration::from_secs(12);
/// why: creating a fix thread also creates its worktree, which takes a while.
const PANIC_REPORT_TIMEOUT: Duration = Duration::from_secs(10);
const WATCH_INTERVAL: Duration = Duration::from_millis(250);
const AUTO_SYNC_ENV: &str = "ROGER_DEV_AUTO_SYNC";
const CRASH_LOOP_WINDOW_SECS: u64 = 15;

#[derive(Debug, Clone)]
pub struct BackendOptions {
    pub port: u16,
    /// why: a random token is made up when none is given.
    pub token: Option<String>,
    pub binaries: Vec<PathBuf>,
    pub dev_root: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    DevStatus(DevBackendStatus),
    DevReload {
        resumed_threads: Result<usize, String>,
        status: DevBackendStatus,
    },
    ViewsBuilt,
    ApplyReady,
    Running,
    /// why: nothing restarts the backend after this until the user asks.
    Stopped(String),
    /// why: the app has to end its event loop and then call `BackendHandle::restart_app`.
    RestartApp,
}

impl BackendEvent {
    pub fn apply(self, state: &mut AppState) {
        match self {
            Self::DevStatus(status) => state.set_dev_backend_status(status),
            Self::DevReload {
                resumed_threads: Ok(count),
                status,
            } => state.apply_dev_backend_reload_result(true, None, count, Some(status)),
            Self::DevReload {
                resumed_threads: Err(error),
                status,
            } => state.apply_dev_backend_reload_result(false, Some(error), 0, Some(status)),
            Self::Running => state.set_backend_stopped(None),
            Self::Stopped(reason) => state.set_backend_stopped(Some(reason)),
            Self::ViewsBuilt | Self::ApplyReady | Self::RestartApp => return,
        }
        state.bump_rev();
    }
}

enum Message {
    ReloadRequested(DevBuildTarget),
    Restart,
    SafePointReady,
    ApplyNow,
    SetAutoSync(bool),
    WaitingReason(Option<String>),
    Built(DevBuildTarget, Result<Built>),
    FilesChanged(Vec<Change>),
    HandOver(std::sync::mpsc::Sender<Handover>),
    AppPanicked {
        panic: AppPanic,
        reported: std::sync::mpsc::Sender<()>,
    },
}

struct HeldReport {
    report: CrashReport,
    reported: Option<std::sync::mpsc::Sender<()>>,
}

#[derive(Debug, PartialEq)]
enum Probe {
    Down,
    Ready,
    TokenRejected,
}

struct Supervisor {
    options: BackendOptions,
    url: String,
    token: String,
    home: PathBuf,
    http: reqwest::Client,
    running: Option<Running>,
    launched_at: Instant,
    healthy_after: Duration,
    dev: DevProgress,
    dev_build: Option<DevBuild>,
    restart_guard: RestartGuard,
    log: BackendLog,
    is_up: bool,
    held_reports: Vec<HeldReport>,
    messages: mpsc::UnboundedSender<Message>,
    events: std::sync::mpsc::Sender<BackendEvent>,
    wake: Arc<OnceLock<WakeCallback>>,
}

pub struct BackendHandle {
    url: String,
    token: String,
    log: BackendLog,
    views_dylib: Option<PathBuf>,
    carried: Option<String>,
    was_auto_restarted: bool,
    messages: mpsc::UnboundedSender<Message>,
    events: std::sync::mpsc::Receiver<BackendEvent>,
    wake: Arc<OnceLock<WakeCallback>>,
    quit: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    runtime: Runtime,
}

impl BackendHandle {
    /// why: blocks until the backend answers or is known not to start.
    pub fn start(options: BackendOptions) -> Result<Self> {
        Self::start_with(options, HEALTHY_AFTER)
    }

    fn start_with(options: BackendOptions, healthy_after: Duration) -> Result<Self> {
        let handover = match options.dev_root {
            Some(_) => ReceivedHandover::from_env()?,
            None => None,
        };
        let carried = handover.as_ref().and_then(|h| h.ui().map(str::to_string));
        let was_auto_restarted = handover
            .as_ref()
            .is_some_and(|h| h.guard().consecutive_auto_restarts > 0);
        let runtime = Runtime::new().context("failed to start the backend supervisor")?;
        let url = format!("http://127.0.0.1:{}", options.port);
        let token = match (&handover, &options.token) {
            (Some(handover), _) => handover.token().to_string(),
            (None, Some(token)) => token.clone(),
            (None, None) => random_token()?,
        };
        let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
        let dev_root = options.dev_root.clone();
        let backend_binary = options
            .binaries
            .iter()
            .find(|path| path.is_file())
            .cloned()
            .or_else(|| options.binaries.first().cloned());
        let dev_build = match dev_root.clone() {
            Some(root) => Some(DevBuild::of_running_app(root, home.clone(), backend_binary)?),
            None => None,
        };
        let views_dylib = dev_build.as_ref().map(|build| build.views_dylib.clone());
        let (messages, inbox) = mpsc::unbounded_channel();
        let (events, event_rx) = std::sync::mpsc::channel();
        let (quit, quit_rx) = watch::channel(false);
        let wake = Arc::new(OnceLock::new());
        let log = BackendLog::new(&token);
        let mut dev = DevProgress::default();
        dev.set_auto_sync(initial_auto_sync_enabled());
        let mut supervisor = Supervisor {
            options,
            url: url.clone(),
            token: token.clone(),
            home,
            http: reqwest::Client::builder()
                .no_proxy()
                .build()
                .context("failed to create the backend HTTP client")?,
            running: None,
            launched_at: Instant::now(),
            healthy_after,
            dev,
            dev_build,
            restart_guard: RestartGuard::default(),
            log: log.clone(),
            is_up: true,
            held_reports: Vec::new(),
            messages: messages.clone(),
            events,
            wake: Arc::clone(&wake),
        };
        let started = runtime.block_on(async {
            let started = match handover {
                Some(handover) => supervisor.take_over(handover).await,
                None => supervisor.ensure().await,
            };
            if started.is_err() {
                supervisor.stop(QUIT_GRACE).await;
            }
            started
        });
        started?;
        if let Some(root) = dev_root.clone() {
            supervisor.publish_dev_status();
            if let Some(build) = &supervisor.dev_build {
                let _ = messages.send(Message::FilesChanged(build.changes_since_build()));
                runtime.spawn(watch_sources(root, build.sources.clone(), messages.clone()));
            }
            report_app_panics(messages.clone());
        }
        let task = runtime.spawn(supervisor.run(inbox, quit_rx));
        Ok(Self {
            url,
            token,
            log,
            views_dylib,
            carried,
            was_auto_restarted,
            messages,
            events: event_rx,
            wake,
            quit,
            task: Some(task),
            runtime,
        })
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.log.lines()
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn is_dev(&self) -> bool {
        self.views_dylib.is_some()
    }

    /// why: the file does not exist before the first change.
    pub fn views_dylib(&self) -> Option<&Path> {
        self.views_dylib.as_deref()
    }

    pub fn wake_with(&self, wake: WakeCallback) {
        let _ = self.wake.set(wake);
    }

    pub fn try_event(&self) -> Option<BackendEvent> {
        self.events.try_recv().ok()
    }

    pub fn reload_dev(&self, target: DevBuildTarget) {
        let _ = self.messages.send(Message::ReloadRequested(target));
    }

    pub fn restart_backend(&self) {
        let _ = self.messages.send(Message::Restart);
    }

    pub fn set_auto_sync(&self, enabled: bool) {
        let _ = self.messages.send(Message::SetAutoSync(enabled));
    }

    pub fn safe_point_ready(&self) {
        let _ = self.messages.send(Message::SafePointReady);
    }

    pub fn apply_now(&self) {
        let _ = self.messages.send(Message::ApplyNow);
    }

    pub fn set_waiting_reason(&self, reason: Option<String>) {
        let _ = self.messages.send(Message::WaitingReason(reason));
    }

    pub fn was_auto_restarted(&self) -> bool {
        self.was_auto_restarted
    }

    pub fn carried(&self) -> Option<&str> {
        self.carried.as_deref()
    }

    /// why: the backend keeps running across a restart; this only returns when the restart failed.
    pub fn restart_app(&self, ui: Option<String>) -> Result<()> {
        let (reply, handover) = std::sync::mpsc::channel();
        let _ = self.messages.send(Message::HandOver(reply));
        let mut handover = handover.recv().context("the backend supervisor is gone")?;
        handover.ui = ui;
        match handover.restart_app()? {}
    }
}

impl Drop for BackendHandle {
    fn drop(&mut self) {
        let _ = self.quit.send(true);
        if let Some(task) = self.task.take() {
            if let Err(err) = self.runtime.block_on(task) {
                eprintln!("[backend] supervisor failed: {err}");
            }
        }
        if let Some(path) = self.views_dylib.as_ref().filter(|path| path.exists()) {
            if let Err(err) = std::fs::remove_file(path) {
                eprintln!("[dev-reload] could not remove {}: {err}", path.display());
            }
        }
    }
}

impl Supervisor {
    async fn run(
        mut self,
        inbox: mpsc::UnboundedReceiver<Message>,
        mut quit: watch::Receiver<bool>,
    ) {
        tokio::select! {
            _ = quit.changed() => {}
            _ = self.supervise(inbox) => {}
        }
        self.stop(QUIT_GRACE).await;
    }

    async fn supervise(&mut self, mut inbox: mpsc::UnboundedReceiver<Message>) {
        let mut restarts = 0;
        loop {
            tokio::select! {
                message = inbox.recv() => match message {
                    Some(Message::ReloadRequested(DevBuildTarget::App))
                        if self.dev.can_restart_app() =>
                    {
                        if self.dev.is_backend_stale() {
                            self.dev.request_restart_with_backend();
                            self.build_next();
                        } else {
                            self.trigger_app_restart();
                        }
                    }
                    Some(Message::ReloadRequested(target)) => {
                        self.dev.request_build(target);
                        self.build_next();
                    }
                    Some(Message::Restart) => {
                        restarts = 0;
                        self.restart().await;
                    }
                    Some(Message::SafePointReady) => {
                        if self.dev.can_auto_restart_app() {
                            self.trigger_app_restart();
                        }
                    }
                    Some(Message::ApplyNow) => {
                        if self.dev.can_restart_app() {
                            if self.dev.is_backend_stale() {
                                self.dev.request_restart_with_backend();
                                self.build_next();
                            } else {
                                self.trigger_app_restart();
                            }
                        }
                    }
                    Some(Message::SetAutoSync(enabled)) => {
                        self.dev.set_auto_sync(enabled);
                        self.build_next();
                        if self.dev.can_auto_restart_app() {
                            self.publish(BackendEvent::ApplyReady);
                        }
                    }
                    Some(Message::WaitingReason(reason)) => {
                        self.dev.set_waiting_safe_point(reason);
                        self.publish_dev_status();
                    }
                    Some(Message::FilesChanged(changes)) => {
                        self.dev.files_changed(changes);
                        self.build_next();
                    }
                    Some(Message::Built(DevBuildTarget::Backend, Ok(Built::BackendIsCurrent))) => {
                        restarts = 0;
                        if let Some(build) = &mut self.dev_build {
                            build.mark_backend_reloaded();
                        }
                        self.dev.backend_reloaded();
                        self.publish_dev_status();
                        self.build_next();
                        if self.dev.can_restart_app()
                            && !self.dev.is_backend_stale()
                            && self.dev.take_pending_app_restart()
                        {
                            self.trigger_app_restart();
                        } else if self.dev.can_auto_restart_app() {
                            self.publish_dev_status();
                            self.publish(BackendEvent::ApplyReady);
                        }
                    }
                    Some(Message::Built(DevBuildTarget::Backend, Ok(Built::Backend))) => {
                        restarts = 0;
                        if self.dev.has_newer_backend_edits() {
                            self.dev.coalesce_backend();
                            self.dev.request_build(DevBuildTarget::Backend);
                            self.build_next();
                        } else {
                            self.finish_reload(Ok(())).await;
                            if let Some(build) = &mut self.dev_build {
                                build.mark_backend_reloaded();
                            }
                            self.build_next();
                            if self.dev.can_auto_restart_app() {
                                self.publish_dev_status();
                                self.publish(BackendEvent::ApplyReady);
                            }
                        }
                    }
                    Some(Message::Built(DevBuildTarget::Backend, built)) => {
                        restarts = 0;
                        self.finish_reload(built.map(drop)).await;
                        self.build_next();
                    }
                    Some(Message::Built(target, built)) => {
                        self.finish_build(target, built);
                        self.build_next();
                    }
                    Some(Message::HandOver(reply)) => {
                        let guard = next_restart_guard(
                            &self.restart_guard,
                            self.dev.auto_sync_enabled(),
                            unix_now_secs(),
                            self.dev_build.as_ref().and_then(DevBuild::app_exe_mtime_nanos),
                        );
                        let _ = reply.send(Handover {
                            token: self.token.clone(),
                            stale_backend_files: self.dev.stale_backend_files(),
                            ui: None,
                            running: self.running.take(),
                            guard,
                        });
                    }
                    Some(Message::AppPanicked { panic, reported }) => {
                        let report = self.log.panic_report(panic, self.is_stale());
                        self.report(report, Some(reported));
                    }
                    None => return,
                },
                status = exited(&mut self.running) => {
                    let output = self.running.take().and_then(Running::into_output);
                    self.is_up = false;
                    match &status {
                        Ok(status) => eprintln!("[backend] exited unexpectedly ({status})"),
                        Err(err) => eprintln!("[backend] could not be watched: {err}"),
                    }
                    if let Some(output) = output {
                        let report = output
                            .crash_report(&self.log, &status, self.is_stale())
                            .await;
                        self.report(report, None);
                    }
                    if self.launched_at.elapsed() >= self.healthy_after {
                        restarts = 0;
                    }
                    if restarts == MAX_RESTARTS {
                        eprintln!("[backend] exceeded max restarts ({MAX_RESTARTS}); not restarting");
                        self.warn_about_held_reports();
                        self.publish(BackendEvent::Stopped(format!(
                            "It kept crashing, even after {MAX_RESTARTS} restarts."
                        )));
                        continue;
                    }
                    restarts += 1;
                    eprintln!("[backend] restarting (attempt {restarts}/{MAX_RESTARTS})");
                    tokio::time::sleep(RESTART_DELAY).await;
                    self.restart().await;
                }
            }
        }
    }

    async fn restart(&mut self) {
        let Err(err) = self.ensure().await else {
            return self.backend_up();
        };
        eprintln!("[backend] restart failed: {err:#}");
        self.warn_about_held_reports();
        // why: a backend that did launch is still watched, so its exit is counted and retried.
        if self.running.is_none() {
            self.publish(BackendEvent::Stopped(format!("{err:#}")));
        }
    }

    async fn take_over(&mut self, handover: ReceivedHandover) -> Result<()> {
        let handover = handover.accept(&self.log)?;
        self.restart_guard = handover.guard;
        let current_exe_mtime_nanos = self
            .dev_build
            .as_ref()
            .and_then(DevBuild::app_exe_mtime_nanos);
        if should_trip_restart_guard(&self.restart_guard, unix_now_secs(), current_exe_mtime_nanos)
        {
            eprintln!(
                "[dev-reload] crash-loop guard triggered (consecutive_auto_restarts={}); pausing auto-sync",
                self.restart_guard.consecutive_auto_restarts
            );
            self.dev.set_auto_sync(false);
        }
        let stale = handover.stale_backend_files.into_iter();
        self.dev
            .files_changed(stale.map(|name| (DevBuildTarget::Backend, name)).collect());
        self.running = handover.running;
        if let Some(running) = &mut self.running {
            if let Some(status) = running.try_wait().context("failed to check the backend")? {
                eprintln!("[backend] exited while the app restarted ({status})");
                self.running = None;
            }
        }
        self.ensure().await
    }

    async fn ensure(&mut self) -> Result<()> {
        match self.probe().await {
            Probe::Ready => return Ok(()),
            Probe::TokenRejected => return Err(self.token_rejected()),
            Probe::Down => {}
        }
        // why: a backend taken over from the previous run may just be slow to answer.
        if self.running.is_none() {
            self.running = Some(self.spawn()?);
            self.launched_at = Instant::now();
        }
        let deadline = Instant::now() + START_TIMEOUT;
        let mut delays = POLL_DELAYS_MS.into_iter();
        while Instant::now() < deadline {
            if let Some(running) = &mut self.running {
                if let Some(status) = running.try_wait().context("failed to check the backend")? {
                    bail!("the backend exited while starting ({status})");
                }
            }
            match self.probe().await {
                Probe::Ready => return Ok(()),
                Probe::TokenRejected => return Err(self.token_rejected()),
                Probe::Down => {}
            }
            let delay = delays.next().unwrap_or(100);
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        bail!(
            "the backend did not answer at {} within {} seconds",
            self.url,
            START_TIMEOUT.as_secs()
        )
    }

    async fn probe(&self) -> Probe {
        let healthy = self
            .http
            .get(format!("{}/api/health", self.url))
            .timeout(HEALTH_TIMEOUT)
            .send()
            .await
            .is_ok_and(|r| r.status() == StatusCode::OK);
        if !healthy {
            return Probe::Down;
        }
        // why: the health route needs no token, so on its own it would accept another app's backend.
        let authorized = self
            .http
            .get(format!("{}/api/streams", self.url))
            .bearer_auth(&self.token)
            .timeout(START_TIMEOUT)
            .send()
            .await;
        match authorized {
            Ok(r) if r.status() == StatusCode::UNAUTHORIZED => Probe::TokenRejected,
            _ => Probe::Ready,
        }
    }

    fn token_rejected(&self) -> anyhow::Error {
        anyhow!(
            "another Roger is already running at {} with a different token. Quit it first, or pass its token with --token",
            self.url
        )
    }

    fn spawn(&self) -> Result<Running> {
        let binary = self
            .options
            .binaries
            .iter()
            .find(|path| path.is_file())
            .context("roger-backend was not found. Build it with `cargo build -p roger-backend`")?;
        let mut command = Command::new(binary);
        command
            .env("PATH", augmented_path(&self.home, std::env::var_os("PATH")))
            .env("ROGER_PORT", self.options.port.to_string())
            .env("ROGER_AUTH_TOKEN", &self.token)
            .env("ROGER_EXIT_WITH_LAUNCHER", "1")
            .stdin(Stdio::piped())
            .kill_on_drop(true);
        match &self.options.dev_root {
            Some(root) => command
                .env("ROGER_DEV", "1")
                .env("ROGER_DEV_ROOT", root)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
            None => command.env_remove("ROGER_DEV").env_remove("ROGER_DEV_ROOT"),
        };
        let child = command
            .spawn()
            .with_context(|| format!("failed to start {}", binary.display()))?;
        Running::started(child, self.options.dev_root.as_ref().map(|_| &self.log))
    }

    async fn stop(&mut self, grace: Duration) {
        let Some(running) = self.running.take() else {
            return;
        };
        if let Err(err) = running.stop(grace).await {
            eprintln!("[backend] could not be stopped: {err}");
        }
    }

    fn build_next(&mut self) {
        if let Some(build) = &self.dev_build {
            if let Some(target) = self.dev.next_build() {
                let build = build.clone();
                let messages = self.messages.clone();
                tokio::spawn(async move {
                    let built = build.build(target).await;
                    let _ = messages.send(Message::Built(target, built));
                });
            }
        }
        self.publish_dev_status();
    }

    fn finish_build(&mut self, target: DevBuildTarget, built: Result<Built>) {
        match built {
            Ok(Built::Views) => {
                self.dev.views_built();
                self.publish(BackendEvent::ViewsBuilt);
            }
            Ok(Built::ViewsNeedNewApp(changes)) => {
                self.dev.views_built();
                self.dev.files_changed(changes);
            }
            Ok(Built::AppIsCurrent(sources)) => {
                self.dev.app_is_current();
                if let Some(build) = &mut self.dev_build {
                    build.sources = sources;
                }
            }
            Ok(Built::App) => {
                self.dev.app_built();
                if self.dev.can_restart_app()
                    && !self.dev.is_backend_stale()
                    && self.dev.take_pending_app_restart()
                {
                    self.trigger_app_restart();
                } else if self.dev.can_auto_restart_app() {
                    self.publish_dev_status();
                    self.publish(BackendEvent::ApplyReady);
                }
            }
            Ok(Built::Backend | Built::BackendIsCurrent) => self.dev.backend_reloaded(),
            Err(err) => self.dev.failed(target, format!("{err:#}")),
        }
    }

    async fn finish_reload(&mut self, built: Result<()>) {
        let reloaded = match built {
            Ok(()) => self.replace_backend().await,
            Err(err) => Err(err),
        };
        let resumed_threads = reloaded.map_err(|err| format!("{err:#}"));
        match &resumed_threads {
            Ok(_) => self.dev.backend_reloaded(),
            Err(error) => self.dev.failed(DevBuildTarget::Backend, error.clone()),
        }
        self.publish(BackendEvent::DevReload {
            resumed_threads,
            status: self.dev.status(),
        });
        if self.dev.can_restart_app()
            && !self.dev.is_backend_stale()
            && self.dev.take_pending_app_restart()
        {
            self.trigger_app_restart();
        }
    }

    fn trigger_app_restart(&mut self) {
        self.dev.restarting_app();
        self.publish_dev_status();
        self.publish(BackendEvent::RestartApp);
    }

    async fn replace_backend(&mut self) -> Result<usize> {
        if self.running.is_none() && self.probe().await != Probe::Down {
            bail!("the running backend was not started by this app, so restart it yourself");
        }
        self.dev.reloading_backend();
        self.publish_dev_status();
        let paused = self.prepare_reload().await.unwrap_or_else(|err| {
            eprintln!("[dev-reload] could not pause running threads: {err:#}");
            0
        });
        self.is_up = false;
        self.stop(RELOAD_GRACE).await;
        self.ensure().await?;
        self.backend_up();
        Ok(paused)
    }

    async fn prepare_reload(&self) -> Result<usize> {
        let reply: serde_json::Value = self
            .http
            .post(format!("{}/api/dev/prepare-reload", self.url))
            .bearer_auth(&self.token)
            .timeout(PREPARE_RELOAD_TIMEOUT)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(reply["paused_orchestrator_tasks"]
            .as_array()
            .map_or(0, Vec::len))
    }

    fn is_stale(&self) -> bool {
        self.dev.is_backend_stale()
    }

    fn report(&mut self, report: CrashReport, reported: Option<std::sync::mpsc::Sender<()>>) {
        self.held_reports.push(HeldReport { report, reported });
        if self.is_up {
            self.send_held_reports();
        }
    }

    fn backend_up(&mut self) {
        self.is_up = true;
        self.publish(BackendEvent::Running);
        self.send_held_reports();
    }

    fn send_held_reports(&mut self) {
        for HeldReport { report, reported } in self.held_reports.drain(..) {
            let sent = report.post(self.http.clone(), self.url.clone(), self.token.clone());
            tokio::spawn(async move {
                sent.await;
                drop(reported);
            });
        }
    }

    fn warn_about_held_reports(&self) {
        if !self.held_reports.is_empty() {
            eprintln!(
                "[dev-errors] {} report(s) wait for the backend to come back",
                self.held_reports.len()
            );
        }
    }

    fn publish_dev_status(&self) {
        self.publish(BackendEvent::DevStatus(self.dev.status()));
    }

    fn publish(&self, event: BackendEvent) {
        let _ = self.events.send(event);
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }
}

/// why: chains the current panic hook; after the supervisor stops, reports go nowhere.
fn report_app_panics(messages: mpsc::UnboundedSender<Message>) {
    let main_thread = std::thread::current().id();
    let print_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        print_panic(info);
        let (reported, wait) = std::sync::mpsc::channel();
        let panic = AppPanic::capture(info);
        let _ = messages.send(Message::AppPanicked { panic, reported });
        // why: a panic on the main thread ends the app, and with it the backend that takes the report.
        if std::thread::current().id() == main_thread {
            let _ = wait.recv_timeout(PANIC_REPORT_TIMEOUT);
        }
    }));
}

async fn exited(running: &mut Option<Running>) -> std::io::Result<ExitStatus> {
    let Some(running) = running else {
        return std::future::pending().await;
    };
    running.wait().await
}

/// why: waits for a quiet pass, so a burst of saves starts one build.
async fn watch_sources(
    root: PathBuf,
    mut seen: SourceTimes,
    messages: mpsc::UnboundedSender<Message>,
) {
    let mut unreported = Vec::new();
    loop {
        tokio::time::sleep(WATCH_INTERVAL).await;
        let scan_root = root.clone();
        let Ok(now) =
            tokio::task::spawn_blocking(move || dev_reload::source_times(&scan_root)).await
        else {
            return;
        };
        let changes = dev_reload::changes_between(&root, &seen, &now);
        seen = now;
        if !changes.is_empty() {
            unreported.extend(changes);
        } else if !unreported.is_empty()
            && messages.send(Message::FilesChanged(std::mem::take(&mut unreported))).is_err()
        {
            return;
        }
    }
}

fn initial_auto_sync_enabled() -> bool {
    match std::env::var(AUTO_SYNC_ENV) {
        Ok(value) => !matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false"),
        Err(_) => true,
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn should_trip_restart_guard(
    guard: &RestartGuard,
    now_unix: u64,
    current_exe_mtime_nanos: Option<u128>,
) -> bool {
    let rapid_loop = guard.consecutive_auto_restarts >= 2
        && now_unix.saturating_sub(guard.last_auto_restart_unix) <= CRASH_LOOP_WINDOW_SECS;
    let same_binary_loop = guard.consecutive_auto_restarts >= 1
        && guard.last_app_mtime_nanos.is_some()
        && guard.last_app_mtime_nanos == current_exe_mtime_nanos;
    rapid_loop || same_binary_loop
}

fn next_restart_guard(
    prev: &RestartGuard,
    auto_sync_enabled: bool,
    now_unix: u64,
    current_exe_mtime_nanos: Option<u128>,
) -> RestartGuard {
    let consecutive_auto_restarts = if auto_sync_enabled
        && prev.consecutive_auto_restarts > 0
        && now_unix.saturating_sub(prev.last_auto_restart_unix) <= CRASH_LOOP_WINDOW_SECS
    {
        prev.consecutive_auto_restarts.saturating_add(1)
    } else {
        1
    };
    RestartGuard {
        consecutive_auto_restarts,
        last_auto_restart_unix: now_unix,
        last_app_mtime_nanos: current_exe_mtime_nanos,
    }
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .context("failed to generate the backend token")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
