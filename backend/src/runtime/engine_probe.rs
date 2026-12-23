use crate::models::{AgentConfig, AppSettings};
use crate::runtime::acp_transport::{AcpClientInitOptions, AcpTransport};
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::engine_errors::{is_auth_required, runs_on_js_runtime};
use crate::runtime::providers;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};

// The first `npx -y` of an adapter downloads it before answering.
const SESSION_STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const READY_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    NotInstalled,
    NeedsRuntime,
    CommandMissing,
    AuthRequired,
    Failed(String),
}

#[derive(Debug)]
pub struct ProbedSession {
    /// The raw `session/new` response.
    pub response: Value,
    pub agent_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReadyEngine {
    pub session: Value,
    pub version: Option<String>,
}

fn missing_command(agent: &AgentConfig) -> ProbeError {
    if runs_on_js_runtime(agent) {
        ProbeError::NeedsRuntime
    } else if agent.id == "agy" && agent.command == "agy" {
        ProbeError::NotInstalled
    } else {
        ProbeError::CommandMissing
    }
}

/// Opens a throwaway ACP session exactly as a chat would, since `initialize` alone succeeds
/// for a signed-out agent.
pub async fn probe_session(
    agent: &AgentConfig,
    settings: &AppSettings,
) -> Result<ProbedSession, ProbeError> {
    let bin =
        AgentRegistry::resolve_command(agent, settings).ok_or_else(|| missing_command(agent))?;
    let cwd = std::env::temp_dir();

    let mut cmd = AgentRegistry::command_for(agent, settings, &bin);
    cmd.envs(&agent.env)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| ProbeError::Failed(format!("failed to launch {}: {e}", bin.display())))?;
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(ProbeError::Failed(
            "agent stdio was unavailable".to_string(),
        ));
    };

    let last_stderr = Arc::new(Mutex::new(None::<String>));
    let stderr_sink = last_stderr.clone();
    let drain = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.trim().is_empty() {
                *stderr_sink.lock().unwrap() = Some(line.trim().to_string());
            }
        }
    });

    let mut transport = AcpTransport::new(stdin, stdout);
    let outcome = tokio::time::timeout(
        SESSION_STARTUP_TIMEOUT,
        open_probe_session(&mut transport, &cwd),
    )
    .await
    .unwrap_or_else(|_| {
        Err(ProbeError::Failed(format!(
            "no session after {}s",
            SESSION_STARTUP_TIMEOUT.as_secs()
        )))
    });
    let _ = child.kill().await;

    match outcome {
        Err(ProbeError::Failed(message)) => {
            // Grandchildren can hold stderr open after the kill, so don't wait for EOF forever.
            let _ = tokio::time::timeout(STDERR_DRAIN_TIMEOUT, drain).await;
            let stderr_line = last_stderr.lock().unwrap().clone();
            Err(ProbeError::Failed(match stderr_line {
                Some(line) => format!("{message} ({line})"),
                None => message,
            }))
        }
        other => other,
    }
}

async fn open_probe_session(
    transport: &mut AcpTransport,
    cwd: &Path,
) -> Result<ProbedSession, ProbeError> {
    let classify = |message: String| {
        if is_auth_required(&message) {
            ProbeError::AuthRequired
        } else {
            ProbeError::Failed(message)
        }
    };
    let init = transport
        .initialize(
            &AcpClientInitOptions::probe(),
            SESSION_STARTUP_TIMEOUT,
            |_| async { None },
        )
        .await
        .map_err(classify)?;
    let id = transport
        .send_request(
            "session/new",
            json!({ "cwd": cwd.to_string_lossy(), "mcpServers": [] }),
        )
        .await
        .map_err(ProbeError::Failed)?;
    let response = transport
        .read_until_response(id, SESSION_STARTUP_TIMEOUT, |_| async { None })
        .await
        .map_err(ProbeError::Failed)?;
    if let Some(error) = response.get("error") {
        if is_auth_required(&error.to_string()) {
            return Err(ProbeError::AuthRequired);
        }
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string());
        return Err(ProbeError::Failed(message));
    }
    Ok(ProbedSession {
        response,
        agent_version: init.agent_version,
    })
}

async fn run_checks(
    agent: &AgentConfig,
    settings: &AppSettings,
) -> Result<ReadyEngine, ProbeError> {
    let cli = match agent.id.as_str() {
        "claude" => {
            let cli = providers::resolve_claude_cli(settings).ok_or(ProbeError::NotInstalled)?;
            if AgentRegistry::resolve_command(agent, settings).is_none() {
                return Err(missing_command(agent));
            }
            let status = providers::claude_auth_status(&cli)
                .await
                .map_err(ProbeError::Failed)?;
            if status.get("loggedIn").and_then(Value::as_bool) != Some(true) {
                return Err(ProbeError::AuthRequired);
            }
            Some(cli)
        }
        "agy" => providers::resolve_antigravity_cli(settings),
        _ => None,
    };
    let probed = probe_session(agent, settings).await?;
    let version = match (probed.agent_version, cli) {
        // The Claude adapter reports its own version, not Claude Code's.
        (Some(v), _) if agent.id != "claude" => Some(v),
        (_, Some(cli)) => providers::run_version_check(&cli).await.ok(),
        _ => None,
    };
    Ok(ReadyEngine {
        session: probed.response,
        version,
    })
}

struct Flight {
    fingerprint: String,
    finished_at: Instant,
    result: Result<ReadyEngine, ProbeError>,
}

type Slot = Arc<tokio::sync::Mutex<Option<Flight>>>;

fn slots() -> &'static Mutex<HashMap<String, Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

fn fingerprint(agent: &AgentConfig, settings: &AppSettings) -> String {
    let env: BTreeMap<_, _> = agent.env.iter().collect();
    format!(
        "{:?}",
        (
            &agent.command,
            &agent.args,
            env,
            &settings.claude_cli_path,
            &settings.antigravity_cli_path,
        )
    )
}

/// Whether the engine can open a session. Overlapping calls share one probe; only a ready
/// result outlives it, so a user's fix shows up on the next check.
pub async fn check_engine(
    agent: &AgentConfig,
    settings: &AppSettings,
    refresh: bool,
) -> Result<ReadyEngine, ProbeError> {
    let requested_at = Instant::now();
    let fingerprint = fingerprint(agent, settings);
    let slot = slots()
        .lock()
        .unwrap()
        .entry(agent.id.clone())
        .or_default()
        .clone();
    let mut last = slot.lock().await;
    if let Some(flight) = last.as_ref().filter(|f| f.fingerprint == fingerprint) {
        let joined = flight.finished_at > requested_at;
        let cached = !refresh && flight.result.is_ok() && flight.finished_at.elapsed() < READY_TTL;
        if joined || cached {
            return flight.result.clone();
        }
    }
    let result = run_checks(agent, settings).await;
    *last = Some(Flight {
        fingerprint,
        finished_at: Instant::now(),
        result: result.clone(),
    });
    result
}

pub fn forget_engine(agent_id: &str) {
    slots().lock().unwrap().remove(agent_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_registry::resolve_mock_acp_binary;
    use std::path::PathBuf;

    fn agent(command: &Path) -> AgentConfig {
        AgentConfig {
            id: format!("probe-test-{}", uuid::Uuid::new_v4()),
            name: "Probe Test".to_string(),
            description: String::new(),
            transport: "acp".to_string(),
            command: command.to_string_lossy().to_string(),
            args: vec![],
            env: HashMap::new(),
            default_model: String::new(),
            enabled: true,
            builtin: false,
        }
    }

    fn mock_binary() -> PathBuf {
        resolve_mock_acp_binary().expect("build roger-mock-acp first")
    }

    #[tokio::test]
    async fn probes_the_mock_agent_session() {
        let settings = AppSettings::default();
        let ready = check_engine(&agent(&mock_binary()), &settings, false)
            .await
            .unwrap();
        assert_eq!(ready.version.as_deref(), Some("0.1.0"));
        let (current, models) =
            providers::parse_acp_models_from_session_result(&ready.session, "mock");
        assert_eq!(current.as_deref(), Some("mock-default"));
        assert_eq!(models.len(), 2);
    }

    #[tokio::test]
    async fn missing_command_is_reported_without_spawning() {
        let missing = agent(Path::new("roger-no-such-agent"));
        assert_eq!(
            check_engine(&missing, &AppSettings::default(), false)
                .await
                .unwrap_err(),
            ProbeError::CommandMissing
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_ready_results_are_cached_until_refresh() {
        let dir = std::env::temp_dir().join(format!("roger-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("agent");
        let agent = agent(&link);
        let settings = AppSettings::default();
        let check = |refresh| check_engine(&agent, &settings, refresh);

        assert_eq!(check(false).await.unwrap_err(), ProbeError::CommandMissing);
        std::os::unix::fs::symlink(mock_binary(), &link).unwrap();
        assert!(check(false).await.is_ok());

        std::fs::remove_file(&link).unwrap();
        assert!(check(false).await.is_ok());
        assert_eq!(check(true).await.unwrap_err(), ProbeError::CommandMissing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn session_auth_error_means_signed_out() {
        let script = concat!(
            "read a; echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}'; ",
            "read b; echo '{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-32000,\"message\":\"Authentication required\"}}'",
        );
        let mut signed_out = agent(Path::new("/bin/sh"));
        signed_out.args = vec!["-c".to_string(), script.to_string()];
        assert_eq!(
            probe_session(&signed_out, &AppSettings::default())
                .await
                .unwrap_err(),
            ProbeError::AuthRequired
        );
    }
}
