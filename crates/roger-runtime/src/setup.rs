use crate::locate::{augmented_path_os, find_executable_in_augmented_path};
use roger_backend_models::models::{AgentConfig, AppSettings, ProviderModelOption};
use crate::agent_registry::AgentRegistry;
use crate::engine_errors::engine_name;
use crate::engine_probe::{check_engine, ProbeError, ReadyEngine};
use crate::providers;
use crate::toolchain::{self, ToolCheck};
use roger_protocol::{ToolId, ToolInstall};
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::process::Command;

const VERSION_TIMEOUT: Duration = Duration::from_secs(4);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const AGY_ORCHESTRATOR_MODEL: &str = "gemini-pro-orchestrator-neon";
const DETAIL_ERROR_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SetupGroup {
    Required,
    Optional,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstallAction {
    Auto { label: String },
    Link { label: String, url: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupTool {
    pub id: &'static str,
    pub name: &'static str,
    pub purpose: &'static str,
    pub group: SetupGroup,
    pub installed: bool,
    pub ready: bool,
    pub version: Option<String>,
    pub detail: String,
    pub install: Option<InstallAction>,
    pub can_sign_in: bool,
    pub installing: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Ready,
    NotInstalled,
    NeedsSignIn,
    NeedsRuntime,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupEngine {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub state: EngineState,
    pub detail: String,
    pub version: Option<String>,
    pub action_tool_id: Option<&'static str>,
    pub install: Option<InstallAction>,
    pub can_sign_in: bool,
    pub installing: bool,
    pub last_error: Option<String>,
    pub models: Vec<ProviderModelOption>,
    pub default_model: String,
    pub orchestrator_model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupStatus {
    pub ready: bool,
    pub homebrew: bool,
    pub tools: Vec<SetupTool>,
    pub engines: Vec<SetupEngine>,
}

#[derive(Default, Clone)]
struct InstallState {
    running: bool,
    error: Option<String>,
}

fn installs() -> &'static Mutex<HashMap<String, InstallState>> {
    static INSTALLS: OnceLock<Mutex<HashMap<String, InstallState>>> = OnceLock::new();
    INSTALLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn install_state(id: &str) -> InstallState {
    installs().lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned().unwrap_or_default()
}

fn set_install_state(id: &str, state: InstallState) {
    installs().lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), state);
}

pub(crate) fn find_brew() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

async fn run_quiet(bin: &Path, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("PATH", augmented_path_os())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    tokio::time::timeout(VERSION_TIMEOUT, cmd.output()).await.ok()?.ok()
}

async fn first_line_version(bin: &Path, args: &[&str]) -> Option<String> {
    let out = run_quiet(bin, args).await?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
}

fn brew_or_link(brew: bool, formula: &str, url: &str) -> InstallAction {
    if brew {
        InstallAction::Auto {
            label: format!("Install with Homebrew (brew install {formula})"),
        }
    } else {
        InstallAction::Link {
            label: "Download".to_string(),
            url: url.to_string(),
        }
    }
}

fn tool(
    id: &'static str,
    name: &'static str,
    purpose: &'static str,
    group: SetupGroup,
) -> SetupTool {
    let state = install_state(id);
    SetupTool {
        id,
        name,
        purpose,
        group,
        installed: false,
        ready: false,
        version: None,
        detail: String::new(),
        install: None,
        can_sign_in: false,
        installing: state.running,
        last_error: state.error,
    }
}

async fn git_tool() -> SetupTool {
    let mut t = tool(
        "git",
        "Git",
        "Tracks changes and runs isolated worktrees for coding chats.",
        SetupGroup::Required,
    );
    #[cfg(target_os = "macos")]
    let bin = {
        let non_stub =
            find_executable_in_augmented_path("git").filter(|p| p != Path::new("/usr/bin/git"));
        let clt_installed = run_quiet(Path::new("/usr/bin/xcode-select"), &["-p"])
            .await
            .is_some_and(|o| o.status.success());
        non_stub.or_else(|| clt_installed.then(|| PathBuf::from("/usr/bin/git")))
    };
    #[cfg(not(target_os = "macos"))]
    let bin = find_executable_in_augmented_path("git");
    match bin {
        Some(bin) => {
            t.installed = true;
            t.ready = true;
            t.version = first_line_version(&bin, &["--version"]).await;
            t.detail = format!("Found at {}", bin.display());
        }
        None => {
            #[cfg(target_os = "macos")]
            {
                t.detail = "Not installed. Installs with Apple's Command Line Tools.".to_string();
                t.install = Some(InstallAction::Auto {
                    label: "Install Command Line Tools".to_string(),
                });
            }
            #[cfg(not(target_os = "macos"))]
            {
                t.detail = "Not installed. Install git using your system package manager.".to_string();
                t.install = Some(InstallAction::Link {
                    label: "Download".to_string(),
                    url: "https://git-scm.com/downloads".to_string(),
                });
            }
        }
    }
    t
}

async fn node_tool() -> SetupTool {
    let mut t = tool(
        "node",
        "Node.js",
        "Runs most MCP servers and the browser tool.",
        SetupGroup::Optional,
    );
    match find_executable_in_augmented_path("node") {
        Some(bin) => {
            t.installed = true;
            t.ready = find_executable_in_augmented_path("npx").is_some();
            t.version = first_line_version(&bin, &["--version"]).await;
            t.detail = if t.ready {
                format!("Found at {}", bin.display())
            } else {
                format!("Found node at {} but not npx", bin.display())
            };
        }
        None => {
            t.detail = "Not installed.".to_string();
            t.install = Some(node_install());
        }
    }
    t
}

async fn gh_tool(brew: bool) -> SetupTool {
    let mut t = tool(
        "gh",
        "GitHub CLI",
        "Shows open and merged pull requests on chats.",
        SetupGroup::Optional,
    );
    match find_executable_in_augmented_path("gh") {
        Some(bin) => {
            t.installed = true;
            t.version = first_line_version(&bin, &["--version"]).await;
            t.ready = run_quiet(&bin, &["auth", "status"])
                .await
                .is_some_and(|o| o.status.success());
            t.detail = if t.ready {
                "Signed in".to_string()
            } else {
                "Not signed in to GitHub.".to_string()
            };
            t.can_sign_in = !t.ready;
        }
        None => {
            t.detail = "Not installed.".to_string();
            t.install = Some(brew_or_link(brew, "gh", "https://cli.github.com"));
        }
    }
    t
}

async fn cloudflared_tool(brew: bool) -> SetupTool {
    let mut t = tool(
        "cloudflared",
        "Cloudflare Tunnel",
        "Optional tunnel to reach Roger from the internet.",
        SetupGroup::Optional,
    );
    match find_executable_in_augmented_path("cloudflared") {
        Some(bin) => {
            t.installed = true;
            t.ready = true;
            t.version = first_line_version(&bin, &["--version"]).await;
            t.detail = format!("Found at {}", bin.display());
        }
        None => {
            t.detail = "Not installed.".to_string();
            t.install = Some(brew_or_link(
                brew,
                "cloudflared",
                "https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/",
            ));
        }
    }
    t
}

fn node_install() -> InstallAction {
    InstallAction::Auto {
        label: "Install Node.js".to_string(),
    }
}

async fn build_tool(id: &'static str, tool_id: ToolId, purpose: &'static str) -> SetupTool {
    let mut t = tool(id, tool_id.name(), purpose, SetupGroup::Optional);
    let found = tokio::task::spawn_blocking(move || toolchain::check(tool_id))
        .await
        .unwrap_or_else(|e| ToolCheck::Broken {
            reason: e.to_string(),
        });
    match found {
        ToolCheck::Ready { version } => {
            t.installed = true;
            t.ready = true;
            t.detail = "Ready to use.".to_string();
            t.version = Some(version);
            return t;
        }
        ToolCheck::Missing => t.detail = "Not installed.".to_string(),
        ToolCheck::Broken { reason } => {
            t.installed = true;
            t.detail = format!("Doesn't run: {reason}");
        }
    }
    t.install = Some(InstallAction::Auto {
        label: format!("Install {}", tool_id.name()),
    });
    t
}

fn claude_models(session: &Value, settings: &AppSettings) -> (String, Vec<ProviderModelOption>) {
    match providers::parse_claude_acp_models_from_session_result(session, settings) {
        Some((current, models, _)) => (current.unwrap_or_default(), models),
        None => {
            let group = providers::list_claude_code_models(settings);
            (group.current_model_id.unwrap_or_default(), group.models)
        }
    }
}

/// Added agents may list models as ACP session `models` or as a `model` config option.
fn acp_models(session: &Value, provider: &str) -> (String, Vec<ProviderModelOption>) {
    let (current, models) = providers::parse_acp_models_from_session_result(session, provider);
    if !models.is_empty() {
        return (current.unwrap_or_default(), models);
    }
    let Some(option) = session
        .pointer("/result/configOptions")
        .and_then(Value::as_array)
        .and_then(|options| {
            options
                .iter()
                .find(|o| o.get("id").and_then(Value::as_str) == Some("model"))
        })
    else {
        return (current.unwrap_or_default(), models);
    };
    let current = option
        .get("currentValue")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(current)
        .unwrap_or_default();
    let models = option
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("value").and_then(Value::as_str)?;
            let name = item.get("name").and_then(Value::as_str).unwrap_or(id);
            Some(ProviderModelOption {
                id: id.to_string(),
                name: name.to_string(),
                provider: provider.to_string(),
                is_default: id == current,
            })
        })
        .collect();
    (current, models)
}

fn agy_orchestrator_model(session: &Value) -> Option<String> {
    session
        .pointer("/result/models/availableModels")?
        .as_array()?
        .iter()
        .any(|m| m.get("modelId").and_then(Value::as_str) == Some(AGY_ORCHESTRATOR_MODEL))
        .then(|| AGY_ORCHESTRATOR_MODEL.to_string())
}

fn engine_view(
    agent: &AgentConfig,
    check: Result<ReadyEngine, ProbeError>,
    settings: &AppSettings,
) -> SetupEngine {
    let name = engine_name(agent).to_string();
    let action_tool = match agent.id.as_str() {
        "claude" => Some("claude"),
        "agy" => Some("antigravity"),
        _ => None,
    };
    let mut engine = SetupEngine {
        id: agent.id.clone(),
        name: name.clone(),
        builtin: agent.builtin,
        state: EngineState::Error,
        detail: String::new(),
        version: None,
        action_tool_id: action_tool,
        install: None,
        can_sign_in: false,
        installing: false,
        last_error: None,
        models: Vec::new(),
        default_model: String::new(),
        orchestrator_model: None,
    };
    match check {
        Ok(ready) => {
            engine.state = EngineState::Ready;
            engine.version = ready.version;
            engine.detail = if action_tool.is_some() {
                "Signed in and ready.".to_string()
            } else {
                "Ready to use.".to_string()
            };
            (engine.default_model, engine.models) = match agent.id.as_str() {
                "claude" => claude_models(&ready.session, settings),
                "agy" => acp_models(&ready.session, "antigravity"),
                id => acp_models(&ready.session, id),
            };
            // The default the user set for an added agent wins unless its live list rules it out.
            let configured = agent.default_model.trim();
            if !agent.builtin
                && !configured.is_empty()
                && (engine.models.is_empty() || engine.models.iter().any(|m| m.id == configured))
            {
                engine.default_model = configured.to_string();
            }
            if agent.id == "agy" {
                engine.orchestrator_model = agy_orchestrator_model(&ready.session);
            }
        }
        Err(ProbeError::NotInstalled) => {
            engine.state = EngineState::NotInstalled;
            if agent.id == "agy" {
                engine.detail =
                    "Comes with the Antigravity app and uses your Google account.".to_string();
                engine.install = Some(InstallAction::Link {
                    label: "Get Antigravity".to_string(),
                    url: "https://antigravity.google/download".to_string(),
                });
            } else {
                engine.detail = "Uses your Claude subscription.".to_string();
                engine.install = Some(InstallAction::Auto {
                    label: "Install Claude Code".to_string(),
                });
            }
        }
        Err(ProbeError::NeedsRuntime) => {
            engine.state = EngineState::NeedsRuntime;
            engine.detail = format!("{name} needs Node.js to run.");
            engine.action_tool_id = Some("node");
            engine.install = Some(node_install());
        }
        Err(ProbeError::AuthRequired) => {
            engine.state = EngineState::NeedsSignIn;
            engine.can_sign_in = action_tool.is_some();
            engine.detail = if engine.can_sign_in {
                format!("{name} is installed but signed out.")
            } else {
                format!("{name} is signed out. Sign in with its own tool, then check again.")
            };
        }
        Err(ProbeError::CommandMissing) => {
            engine.detail = format!(
                "Couldn't find the command `{}`. Install it or fix this agent's command in Settings.",
                agent.command
            );
        }
        Err(ProbeError::Failed(message)) => {
            let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = message.chars().take(DETAIL_ERROR_CHARS).collect();
            engine.detail = format!("{name} couldn't start a session: {short}");
        }
    }
    if let Some(tool_id) = engine.action_tool_id {
        let state = install_state(tool_id);
        engine.installing = state.running;
        engine.last_error = state.error;
    }
    engine
}

/// Claude Code and Gemini lead, then added agents in registry order.
fn engine_agents(registry: &AgentRegistry) -> Vec<AgentConfig> {
    let mut agents = registry.list();
    agents.retain(|a| a.enabled);
    agents.sort_by_key(|a| match a.id.as_str() {
        "claude" => 0,
        "agy" => 1,
        _ => 2,
    });
    agents
}

pub async fn check_engines(
    settings: &AppSettings,
    registry: &AgentRegistry,
    refresh: bool,
) -> Vec<SetupEngine> {
    join_all(engine_agents(registry).into_iter().map(|agent| async move {
        let check = check_engine(&agent, settings, refresh).await;
        engine_view(&agent, check, settings)
    }))
    .await
}

pub async fn status(settings: &AppSettings, registry: &AgentRegistry, refresh: bool) -> SetupStatus {
    let brew = find_brew().is_some();
    let (git, node, gh, rust, nextest, cloudflared, engines) = tokio::join!(
        git_tool(),
        node_tool(),
        gh_tool(brew),
        build_tool("rust", ToolId::Rust, "Builds and tests Rust projects."),
        build_tool(
            "cargo-nextest",
            ToolId::CargoNextest,
            "Runs a Rust project's tests before Roger merges.",
        ),
        cloudflared_tool(brew),
        check_engines(settings, registry, refresh),
    );
    let ready = git.ready && engines.iter().any(|e| e.state == EngineState::Ready);
    SetupStatus {
        ready,
        homebrew: brew,
        tools: vec![git, node, gh, rust, nextest, cloudflared],
        engines,
    }
}

fn roger_install(tool: ToolId) -> Result<(PathBuf, Vec<String>), String> {
    let install = ToolInstall {
        tools: vec![tool],
        sign_in: false,
    };
    Ok((toolchain::install_program()?, install.args()))
}

fn install_command(id: &str) -> Result<(PathBuf, Vec<String>), String> {
    match id {
        #[cfg(target_os = "macos")]
        "git" => Ok((
            PathBuf::from("/usr/bin/xcode-select"),
            vec!["--install".to_string()],
        )),
        "claude" => roger_install(ToolId::ClaudeCode),
        "node" => roger_install(ToolId::Node),
        "gh" => roger_install(ToolId::GithubCli),
        "rust" => roger_install(ToolId::Rust),
        "cargo-nextest" => roger_install(ToolId::CargoNextest),
        "cloudflared" => {
            let brew = find_brew().ok_or_else(|| {
                format!("Homebrew is not installed, so {id} can't be installed automatically")
            })?;
            Ok((brew, vec!["install".to_string(), id.to_string()]))
        }
        other => Err(format!("{other} can't be installed automatically")),
    }
}

async fn run_install(id: &str, bin: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("PATH", augmented_path_os())
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("NONINTERACTIVE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(INSTALL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("Installing {id} timed out"))?
        .map_err(|e| format!("Failed to start the {id} installer: {e}"))?;
    // xcode-select exits non-zero when it hands off to the macOS installer dialog or it's already installed.
    if out.status.success() || id == "git" {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last_line = |s: &str| s.lines().rev().find(|l| !l.trim().is_empty()).map(str::to_string);
    let last = last_line(&stderr)
        .or_else(|| last_line(&stdout))
        .unwrap_or_default()
        .trim()
        .to_string();
    Err(format!("Installing {id} failed ({}): {last}", out.status))
}

/// Starts the installer in the background; poll `status` for progress.
pub fn start_install(id: &str) -> Result<(), String> {
    let (bin, args) = install_command(id)?;
    {
        let mut map = installs().lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(id.to_string()).or_default();
        if entry.running {
            return Err(format!("{id} is already installing"));
        }
        entry.running = true;
        entry.error = None;
    }
    let id = id.to_string();
    tokio::spawn(async move {
        let result = run_install(&id, &bin, &args).await;
        set_install_state(
            &id,
            InstallState {
                running: false,
                error: result.err(),
            },
        );
    });
    Ok(())
}

fn sign_in_command(id: &str, settings: &AppSettings) -> Result<(PathBuf, &'static [&'static str]), String> {
    match id {
        "claude" => providers::resolve_claude_cli(settings)
            .map(|b| (b, &["auth", "login"][..]))
            .ok_or_else(|| "Claude Code is not installed".to_string()),
        "antigravity" => providers::resolve_antigravity_cli(settings)
            .map(|b| (b, &["acp", "--login"][..]))
            .ok_or_else(|| "Antigravity is not installed".to_string()),
        "gh" => find_executable_in_augmented_path("gh")
            .map(|b| (b, &["auth", "login"][..]))
            .ok_or_else(|| "GitHub CLI is not installed".to_string()),
        other => Err(format!("{other} has no sign-in step")),
    }
}

#[cfg(target_os = "macos")]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(target_os = "macos")]
pub async fn open_sign_in(id: &str, settings: &AppSettings, data_dir: &Path) -> Result<(), String> {
    let (bin, args) = sign_in_command(id, settings)?;
    let mut line = shell_quote(&bin.to_string_lossy());
    for a in args {
        line.push(' ');
        line.push_str(a);
    }
    let path_env = augmented_path_os();
    let script = format!(
        "#!/bin/bash\nexport PATH={}\nclear\n{line}\necho\necho \"Done. Close this window and return to Roger.\"\n",
        shell_quote(&path_env.to_string_lossy())
    );
    let dir = data_dir.join("setup");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    let file = dir.join(format!("sign-in-{id}.command"));
    std::fs::write(&file, script).map_err(|e| format!("Failed to write {}: {e}", file.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Failed to make {} executable: {e}", file.display()))?;
    }
    let out = Command::new("/usr/bin/open")
        .args(["-a", "Terminal"])
        .arg(&file)
        .output()
        .await
        .map_err(|e| format!("Failed to open Terminal: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Failed to open Terminal: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub async fn open_sign_in(
    id: &str,
    settings: &AppSettings,
    _data_dir: &Path,
) -> Result<(), String> {
    let (bin, args) = sign_in_command(id, settings)?;
    let display_bin = bin
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_else(|| bin.to_str().unwrap_or(""));
    let cmd = if args.is_empty() {
        display_bin.to_string()
    } else {
        format!("{display_bin} {}", args.join(" "))
    };
    Err(format!(
        "Automatic terminal launch is not supported on this platform. Run `{cmd}` in a terminal on this machine to sign in."
    ))
}
