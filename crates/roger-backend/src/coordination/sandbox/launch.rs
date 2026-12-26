//! One run of a sandbox: its folder, its process and its way out.

use super::egress::EgressProxy;
use super::profile::{Profile, SANDBOX_EXEC};
use super::record::{delete_root, Record};
use super::sweep::kill_processes_in;
use super::tools::AgentTools;
use crate::integrations::external::find_executable_in_augmented_path;
use crate::models::AppSettings;
use crate::runtime::process_tree;
use crate::sandbox_mode::SEEDED_FILE;
use ring::rand::{SecureRandom, SystemRandom};
use std::fs::{self, DirBuilder, File};
use std::io::{Read, Seek, SeekFrom};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, ChildStdin, Command};

const BUNDLE_TIMEOUT: Duration = Duration::from_secs(60);
const READY_POLL: Duration = Duration::from_millis(100);
const LOG_TAIL_BYTES: u64 = 4 * 1024;
const LOG_TAIL_LINES: usize = 15;

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    /// Holds one folder per sandbox. Outside the home folder, which sandboxes cannot read.
    pub roots: PathBuf,
    /// The user's real home folder.
    pub home: PathBuf,
    /// Copied into each sandbox, so rebuilding the live app does not change a running one.
    pub backend_bin: PathBuf,
    /// The checkout the app runs from. Sandboxes are only available when there is one.
    pub dev_root: Option<PathBuf>,
    /// Used in place of bundling `src/lib/mockClient.ts`.
    pub prebuilt_client_js: Option<String>,
    /// A sandbox fills itself with demo data after it starts listening; wait for that too.
    pub wait_for_demo_data: bool,
    pub ready_timeout: Duration,
    pub idle_timeout: Duration,
    /// How often a running sandbox is checked for having exited or gone unused.
    pub watch_interval: Duration,
}

impl LaunchConfig {
    pub fn from_env() -> Self {
        let temp = std::env::temp_dir();
        Self {
            roots: temp.canonicalize().unwrap_or(temp).join("roger-sandboxes"),
            home: dirs::home_dir().unwrap_or_default(),
            backend_bin: std::env::current_exe().unwrap_or_default(),
            dev_root: std::env::var_os("ROGER_DEV_ROOT").map(PathBuf::from),
            prebuilt_client_js: None,
            wait_for_demo_data: true,
            ready_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(30 * 60),
            watch_interval: Duration::from_secs(1),
        }
    }

    pub fn unsupported_reason(&self) -> Option<&'static str> {
        if !cfg!(target_os = "macos") {
            Some("Sandboxes need macOS.")
        } else if !Path::new(SANDBOX_EXEC).is_file() {
            Some("Sandboxes need /usr/bin/sandbox-exec, which is missing.")
        } else if self.dev_root.is_none() {
            Some("Sandboxes are only available when Roger runs from source.")
        } else if crate::sandbox_mode::enabled() {
            Some("A sandbox cannot start another sandbox.")
        } else {
            None
        }
    }
}

pub struct Ready {
    pub port: u16,
    pub token: String,
    pub client_js: String,
}

struct Process {
    child: Child,
    pid: u32,
    started: Option<String>,
    /// The sandbox exits when this closes, which also covers this backend being killed.
    _stdin: Option<ChildStdin>,
    /// Opened before the sandbox ran, so it cannot be swapped for a link to something else.
    log: File,
}

pub struct Instance {
    root: PathBuf,
    process: Option<Process>,
    proxy: Option<EgressProxy>,
}

fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not generate a sandbox token".to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn free_port() -> Result<u16, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|e| format!("Could not find a free port: {e}"))
}

fn context<T>(what: &str, result: std::io::Result<T>) -> Result<T, String> {
    result.map_err(|e| format!("Could not {what}: {e}"))
}

fn private_dir(path: &Path) -> Result<(), String> {
    context(
        &format!("create {}", path.display()),
        DirBuilder::new().mode(0o700).create(path),
    )
}

async fn bundle_client(dev_root: &Path) -> Result<String, String> {
    let bun = find_executable_in_augmented_path("bun")
        .ok_or("Bundling the sandbox client needs bun, which was not found")?;
    let entry = dev_root.join("src/lib/mockClient.ts");
    let mut command = Command::new(bun);
    command
        .arg("build")
        .arg(&entry)
        .args(["--format=iife", "--minify", "--target=browser"])
        .current_dir(dev_root)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(BUNDLE_TIMEOUT, command.output())
        .await
        .map_err(|_| "Bundling the sandbox client timed out".to_string())?;
    let output = context("run bun", output)?;
    if !output.status.success() {
        return Err(format!(
            "Could not bundle {}: {}",
            entry.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("The bundled client is not text: {e}"))
}

/// `program` under the sandbox's profile, with the environment a sandbox gets and nothing else.
pub(super) fn sandbox_command(
    root: &Path,
    program: &Path,
    port: u16,
    proxy_port: u16,
    token: &str,
) -> Command {
    let inherited =
        |name: &str, fallback: &str| std::env::var(name).unwrap_or_else(|_| fallback.to_string());
    let user = inherited("USER", "sandbox");
    let proxy = format!("http://127.0.0.1:{proxy_port}");
    let no_proxy = "127.0.0.1,localhost";
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-f")
        .arg(root.join("profile.sb"))
        .arg(program)
        .env_clear()
        .env("ROGER_SANDBOX", "1")
        .env("ROGER_PORT", port.to_string())
        .env("ROGER_AUTH_TOKEN", token)
        .env("ROGER_DATA_DIR", root.join("data"))
        .env("HOME", root.join("home"))
        .env("LOGNAME", inherited("LOGNAME", &user))
        .env("USER", user)
        .env("LANG", inherited("LANG", "en_US.UTF-8"))
        .env("TMPDIR", root.join("tmp"))
        .env("CLAUDE_CODE_TMPDIR", root.join("tmp"))
        .env(
            "PATH",
            format!(
                "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                root.join("bin").display()
            ),
        )
        .env("HTTPS_PROXY", &proxy)
        .env("https_proxy", &proxy)
        .env("NO_PROXY", no_proxy)
        .env("no_proxy", no_proxy)
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("ROGER_DISABLE_PREWARM", "1")
        .env("ROGER_ACTIVITY_SUMMARY_DISABLE_BACKGROUND", "1")
        .current_dir(root);
    command
}

impl Instance {
    pub fn new(config: &LaunchConfig, id: &str) -> Self {
        Self {
            root: config.roots.join(id),
            process: None,
            proxy: None,
        }
    }

    /// Everything started here is held by `self`, so `destroy` cleans up after a failed or
    /// abandoned launch too.
    pub async fn launch(
        &mut self,
        config: &LaunchConfig,
        artifact_id: &str,
        settings: &AppSettings,
        on_tools: impl FnOnce(bool),
    ) -> Result<Ready, String> {
        let client_js = match (&config.prebuilt_client_js, &config.dev_root) {
            (Some(js), _) => js.clone(),
            (None, Some(dev_root)) => bundle_client(dev_root).await?,
            (None, None) => return Err("There is no checkout to bundle the client from".into()),
        };
        let home = context("resolve the home folder", config.home.canonicalize())?;
        let tools = AgentTools::discover(&home, settings).await;
        on_tools(tools.model_available());
        let owner_pid = std::process::id();
        let mut record = Record {
            id: self.id(),
            artifact_id: artifact_id.to_string(),
            pid: None,
            started: None,
            owner_pid,
            owner_started: process_tree::start_time(owner_pid)
                .await
                .ok_or("Could not read this backend's start time")?,
        };
        self.prepare_root(config, &home, &tools, &record)?;
        let proxy = context("start the egress proxy", EgressProxy::start(None).await)?;
        let proxy_port = proxy.port;
        self.proxy = Some(proxy);
        let token = random_token()?;
        let roots = context("resolve the sandbox folder", config.roots.canonicalize())?;
        let temp = context(
            "resolve the temp folder",
            std::env::temp_dir().canonicalize(),
        )?;
        let readable = tools.readable(&home);
        let mut retried = false;
        loop {
            let port = free_port()?;
            let profile = Profile {
                root: &self.root,
                roots: &roots,
                home: &home,
                temp: &temp,
                readable: &readable,
                port,
                proxy_port,
            }
            .render()?;
            context(
                "write the sandbox profile",
                fs::write(self.root.join("profile.sb"), profile),
            )?;
            self.spawn(&tools, port, proxy_port, &token)?;
            self.record_process(&mut record).await?;
            match self.wait_ready(config, port).await {
                Ok(()) => {
                    return Ok(Ready {
                        port,
                        token,
                        client_js,
                    })
                }
                Err(reason) => {
                    let tail = self.log_tail().replace(&token, "[token]");
                    // Another program can take the port between choosing and binding it.
                    if !retried && tail.contains("Failed to bind") {
                        retried = true;
                        self.kill().await;
                        continue;
                    }
                    return Err(format!("The sandbox did not start: {reason}\n{tail}"));
                }
            }
        }
    }

    fn id(&self) -> String {
        self.root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub(super) fn prepare_root(
        &self,
        config: &LaunchConfig,
        home: &Path,
        tools: &AgentTools,
        record: &Record,
    ) -> Result<(), String> {
        if fs::symlink_metadata(&config.roots).is_err() {
            private_dir(&config.roots)?;
        }
        let roots = context("resolve the sandbox folder", config.roots.canonicalize())?;
        if roots != config.roots || roots.starts_with(home) {
            return Err(format!(
                "{} must be a real folder outside the home folder",
                config.roots.display()
            ));
        }
        private_dir(&self.root)?;
        // Before anything else, so a half-made folder is still recognised and cleared up.
        record.write(&self.root)?;
        for dir in ["data", "home", "home/Library", "tmp", "bin", "repos"] {
            private_dir(&self.root.join(dir))?;
        }
        let bin = self.root.join("bin");
        context(
            "copy the backend into the sandbox",
            fs::copy(&config.backend_bin, bin.join("roger-backend")),
        )?;
        // Agents run a project's tests through npm, which sits beside node.
        let npm = tools
            .node
            .as_ref()
            .and_then(|node| node.with_file_name("npm").canonicalize().ok());
        for (name, target) in [
            ("claude", &tools.claude),
            ("node", &tools.node),
            ("npm", &npm),
        ] {
            if let Some(target) = target {
                context(&format!("link {name}"), symlink(target, bin.join(name)))?;
            }
        }
        context(
            "link the keychains",
            symlink(
                home.join("Library/Keychains"),
                self.root.join("home/Library/Keychains"),
            ),
        )
    }

    /// Always through `sandbox-exec`: a profile that cannot be applied means nothing runs.
    fn spawn(
        &mut self,
        tools: &AgentTools,
        port: u16,
        proxy_port: u16,
        token: &str,
    ) -> Result<(), String> {
        let root = &self.root;
        let log_path = root.join("backend.log");
        let log = context("create the sandbox log", File::create(&log_path))?;
        let errors = context("open the sandbox log", log.try_clone())?;
        let reader = context("open the sandbox log", File::open(&log_path))?;
        let mut command = sandbox_command(
            root,
            &root.join("bin/roger-backend"),
            port,
            proxy_port,
            token,
        );
        command
            .stdin(Stdio::piped())
            .stdout(log)
            .stderr(errors)
            .process_group(0)
            .kill_on_drop(true);
        if let Some(adapter) = &tools.adapter {
            command.env("ROGER_SANDBOX_CLAUDE_ACP", adapter);
        }
        let mut child = context("run sandbox-exec", command.spawn())?;
        let pid = child.id().ok_or("The sandbox exited immediately")?;
        let stdin = child.stdin.take();
        self.process = Some(Process {
            child,
            pid,
            started: None,
            _stdin: stdin,
            log: reader,
        });
        Ok(())
    }

    async fn record_process(&mut self, record: &mut Record) -> Result<(), String> {
        let Some(process) = self.process.as_mut() else {
            return Ok(());
        };
        process.started = process_tree::start_time(process.pid).await;
        record.pid = Some(process.pid);
        record.started = process.started.clone();
        record.write(&self.root)
    }

    async fn wait_ready(&mut self, config: &LaunchConfig, port: u16) -> Result<(), String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;
        let health = format!("http://127.0.0.1:{port}/api/health");
        let seeded = self.root.join("data").join(SEEDED_FILE);
        let probe = async {
            loop {
                if let Some(status) = self.exit_status() {
                    return Err(format!("it exited ({status})"));
                }
                let healthy = client
                    .get(&health)
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success());
                if healthy && (!config.wait_for_demo_data || seeded.exists()) {
                    return Ok(());
                }
                tokio::time::sleep(READY_POLL).await;
            }
        };
        tokio::time::timeout(config.ready_timeout, probe)
            .await
            .unwrap_or_else(|_| {
                Err(format!(
                    "it was not ready after {} seconds",
                    config.ready_timeout.as_secs()
                ))
            })
    }

    /// `Some` once the sandbox's process has ended.
    pub fn exit_status(&mut self) -> Option<String> {
        match self.process.as_mut()?.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(status.to_string()),
            Err(e) => Some(e.to_string()),
        }
    }

    pub fn log_tail(&mut self) -> String {
        let Some(process) = self.process.as_mut() else {
            return String::new();
        };
        let log = &mut process.log;
        let mut bytes = Vec::new();
        let read = log
            .metadata()
            .and_then(|m| log.seek(SeekFrom::Start(m.len().saturating_sub(LOG_TAIL_BYTES))))
            .and_then(|_| log.take(LOG_TAIL_BYTES).read_to_end(&mut bytes));
        if let Err(e) = read {
            return format!("(could not read the log: {e})");
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(LOG_TAIL_LINES)..].join("\n")
    }

    /// SIGTERM to the process group and everything below it, then SIGKILL after a short grace.
    async fn kill(&mut self) {
        let Some(mut process) = self.process.take() else {
            return;
        };
        let tree = match &process.started {
            Some(started) => process_tree::snapshot_tree(process.pid, started).await,
            None => process_tree::snapshot_descendants(&[process.pid]).await,
        };
        signal_group(process.pid, libc::SIGTERM);
        tree.terminate().await;
        signal_group(process.pid, libc::SIGKILL);
        // Killing one that has already been reaped is an error.
        if !matches!(process.child.try_wait(), Ok(Some(_))) {
            if let Err(e) = process.child.kill().await {
                eprintln!("[sandbox] could not reap process {}: {e}", process.pid);
            }
        }
    }

    pub async fn destroy(mut self) {
        self.kill().await;
        kill_processes_in(&self.root).await;
        self.proxy = None;
        delete_root(&self.root);
    }
}

fn signal_group(pid: u32, signal: i32) {
    if let Ok(pid) = i32::try_from(pid) {
        if pid > 1 {
            // SAFETY: a plain syscall; a group that is already gone only returns ESRCH.
            unsafe {
                libc::killpg(pid, signal);
            }
        }
    }
}
