//! Starts, watches and stops the backend process this app runs against. A backend that was
//! already running is used as it is and never stopped.

mod crash_reports;
mod dev_reload;
mod env;
#[cfg(test)]
mod tests;

pub use env::{backend_binary_candidates, bundle_resources_dir, repo_root};

use anyhow::{anyhow, bail, Context, Result};
use crash_reports::{AppPanic, BackendLog, CrashReport, ProcessOutput};
use dev_reload::DevProgress;
use env::augmented_path;
use reqwest::StatusCode;
use roger_core::{DevBackendState, DevBackendStatus};
use roger_state::{AppState, WakeCallback};
use std::io::Read;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::process::{Child, ChildStdin, Command};
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

const MAX_RESTARTS: u32 = 3;
const RESTART_DELAY: Duration = Duration::from_millis(500);
const START_TIMEOUT: Duration = Duration::from_secs(9);
const HEALTH_TIMEOUT: Duration = Duration::from_millis(250);
const POLL_DELAYS_MS: [u64; 6] = [20, 30, 40, 50, 75, 100];
const QUIT_GRACE: Duration = Duration::from_secs(2);
const RELOAD_GRACE: Duration = Duration::from_secs(3);
const PREPARE_RELOAD_TIMEOUT: Duration = Duration::from_secs(12);
/// Creating a fix thread also creates its worktree, which takes a while.
const PANIC_REPORT_TIMEOUT: Duration = Duration::from_secs(10);
const WATCH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct BackendOptions {
    pub port: u16,
    /// A random one is made up when absent.
    pub token: Option<String>,
    pub binaries: Vec<PathBuf>,
    /// The checkout to watch and rebuild from; only set in dev mode.
    pub dev_root: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    DevStatus(DevBackendStatus),
    DevReload {
        resumed_threads: Result<usize, String>,
        status: DevBackendStatus,
    },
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
        }
        state.bump_rev();
    }
}

enum Message {
    ReloadRequested,
    Built(Result<()>),
    FilesChanged(Vec<String>),
    AppPanicked {
        panic: AppPanic,
        reported: std::sync::mpsc::Sender<()>,
    },
}

struct HeldReport {
    report: CrashReport,
    /// Dropped once the report was sent.
    reported: Option<std::sync::mpsc::Sender<()>>,
}

#[derive(Debug, PartialEq)]
enum Probe {
    Down,
    Ready,
    TokenRejected,
}

struct Running {
    child: Child,
    /// The backend stops itself when this closes, which also covers this app crashing.
    stdin: Option<ChildStdin>,
    /// Only captured in dev mode.
    output: Option<ProcessOutput>,
}

struct Supervisor {
    options: BackendOptions,
    url: String,
    token: String,
    home: PathBuf,
    http: reqwest::Client,
    running: Option<Running>,
    dev: DevProgress,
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
    dev: bool,
    messages: mpsc::UnboundedSender<Message>,
    events: std::sync::mpsc::Receiver<BackendEvent>,
    wake: Arc<OnceLock<WakeCallback>>,
    quit: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    runtime: Runtime,
}

impl BackendHandle {
    /// Returns once the backend answers, or with the reason it could not be started.
    pub fn start(options: BackendOptions) -> Result<Self> {
        let runtime = Runtime::new().context("failed to start the backend supervisor")?;
        let url = format!("http://127.0.0.1:{}", options.port);
        let token = match &options.token {
            Some(token) => token.clone(),
            None => random_token()?,
        };
        let dev_root = options.dev_root.clone();
        let (messages, inbox) = mpsc::unbounded_channel();
        let (events, event_rx) = std::sync::mpsc::channel();
        let (quit, quit_rx) = watch::channel(false);
        let wake = Arc::new(OnceLock::new());
        let mut supervisor = Supervisor {
            options,
            url: url.clone(),
            token: token.clone(),
            home: std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?,
            http: reqwest::Client::builder()
                .no_proxy()
                .build()
                .context("failed to create the backend HTTP client")?,
            running: None,
            dev: DevProgress::new(),
            log: BackendLog::new(&token),
            is_up: true,
            held_reports: Vec::new(),
            messages: messages.clone(),
            events,
            wake: Arc::clone(&wake),
        };
        let started = runtime.block_on(async {
            let started = supervisor.ensure().await;
            if started.is_err() {
                supervisor.stop(QUIT_GRACE).await;
            }
            started
        });
        started?;
        if let Some(root) = dev_root.clone() {
            supervisor.publish(BackendEvent::DevStatus(supervisor.dev.status()));
            runtime.spawn(watch_sources(root, messages.clone()));
            report_app_panics(messages.clone());
        }
        let task = runtime.spawn(supervisor.run(inbox, quit_rx));
        Ok(Self {
            url,
            token,
            dev: dev_root.is_some(),
            messages,
            events: event_rx,
            wake,
            quit,
            task: Some(task),
            runtime,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn is_dev(&self) -> bool {
        self.dev
    }

    pub fn wake_with(&self, wake: WakeCallback) {
        let _ = self.wake.set(wake);
    }

    pub fn try_event(&self) -> Option<BackendEvent> {
        self.events.try_recv().ok()
    }

    pub fn reload_dev(&self) {
        let _ = self.messages.send(Message::ReloadRequested);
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
                    Some(Message::ReloadRequested) => self.start_build(),
                    Some(Message::FilesChanged(names)) => {
                        self.dev.files_changed(names);
                        self.publish(BackendEvent::DevStatus(self.dev.status()));
                    }
                    Some(Message::Built(built)) => {
                        restarts = 0;
                        self.finish_reload(built).await;
                    }
                    Some(Message::AppPanicked { panic, reported }) => {
                        let report = self.log.panic_report(panic, self.is_stale());
                        self.report(report, Some(reported));
                    }
                    None => return,
                },
                status = exited(&mut self.running) => {
                    let output = self.running.take().and_then(|running| running.output);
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
                    if restarts == MAX_RESTARTS {
                        eprintln!("[backend] exceeded max restarts ({MAX_RESTARTS}); not restarting");
                        self.warn_about_held_reports();
                        continue;
                    }
                    restarts += 1;
                    eprintln!("[backend] restarting (attempt {restarts}/{MAX_RESTARTS})");
                    tokio::time::sleep(RESTART_DELAY).await;
                    match self.ensure().await {
                        Ok(()) => self.backend_up(),
                        Err(err) => {
                            eprintln!("[backend] restart failed: {err:#}");
                            self.warn_about_held_reports();
                        }
                    }
                }
            }
        }
    }

    async fn ensure(&mut self) -> Result<()> {
        match self.probe().await {
            Probe::Ready => return Ok(()),
            Probe::TokenRejected => return Err(self.token_rejected()),
            Probe::Down => {}
        }
        self.running = Some(self.spawn()?);
        let deadline = Instant::now() + START_TIMEOUT;
        let mut delays = POLL_DELAYS_MS.into_iter();
        while Instant::now() < deadline {
            if let Some(running) = &mut self.running {
                if let Some(status) = running.child.try_wait().context("failed to check the backend")? {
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
        let mut child = command
            .spawn()
            .with_context(|| format!("failed to start {}", binary.display()))?;
        let stdin = child.stdin.take();
        let output = match self.options.dev_root {
            Some(_) => Some(self.log.capture(&mut child)?),
            None => None,
        };
        Ok(Running {
            child,
            stdin,
            output,
        })
    }

    async fn stop(&mut self, grace: Duration) {
        let Some(mut running) = self.running.take() else {
            return;
        };
        drop(running.stdin.take());
        if tokio::time::timeout(grace, running.child.wait()).await.is_err() {
            if let Err(err) = running.child.kill().await {
                eprintln!("[backend] could not be stopped: {err}");
            }
        }
    }

    fn start_build(&mut self) {
        let Some(root) = self.options.dev_root.clone() else {
            return;
        };
        if self.dev.is_building() {
            return;
        }
        self.dev.building();
        self.publish(BackendEvent::DevStatus(self.dev.status()));
        let messages = self.messages.clone();
        let home = self.home.clone();
        tokio::spawn(async move {
            let built = dev_reload::build_backend(&root, &home).await;
            let _ = messages.send(Message::Built(built));
        });
    }

    async fn finish_reload(&mut self, built: Result<()>) {
        let reloaded = match built {
            Ok(()) => self.replace_backend().await,
            Err(err) => Err(err),
        };
        let resumed_threads = reloaded.map_err(|err| format!("{err:#}"));
        match &resumed_threads {
            Ok(_) => self.dev.reloaded(),
            Err(error) => self.dev.failed(error.clone()),
        }
        self.publish(BackendEvent::DevReload {
            resumed_threads,
            status: self.dev.status(),
        });
    }

    async fn replace_backend(&mut self) -> Result<usize> {
        if self.running.is_none() && self.probe().await != Probe::Down {
            bail!("the running backend was not started by this app, so restart it yourself");
        }
        self.dev.reloading();
        self.publish(BackendEvent::DevStatus(self.dev.status()));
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
        self.dev.status().state == DevBackendState::Stale
    }

    fn report(&mut self, report: CrashReport, reported: Option<std::sync::mpsc::Sender<()>>) {
        self.held_reports.push(HeldReport { report, reported });
        if self.is_up {
            self.send_held_reports();
        }
    }

    fn backend_up(&mut self) {
        self.is_up = true;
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

    fn publish(&self, event: BackendEvent) {
        let _ = self.events.send(event);
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }
}

/// Adds to the current panic hook. After the supervisor stops, reports go nowhere.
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
    running.child.wait().await
}

async fn watch_sources(root: PathBuf, messages: mpsc::UnboundedSender<Message>) {
    let mut seen = None;
    loop {
        let scan_root = root.clone();
        let Ok(now) =
            tokio::task::spawn_blocking(move || dev_reload::source_times(&scan_root)).await
        else {
            return;
        };
        if let Some(before) = seen.replace(now) {
            let after = seen.as_ref().expect("just replaced");
            let names = dev_reload::changed_names(&before, after);
            if !names.is_empty() && messages.send(Message::FilesChanged(names)).is_err() {
                return;
            }
        }
        tokio::time::sleep(WATCH_INTERVAL).await;
    }
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .context("failed to generate the backend token")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
