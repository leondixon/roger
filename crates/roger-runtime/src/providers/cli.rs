use roger_backend_models::models::{AppSettings, ProviderPermissionModeOption};
use crate::acp_transport::strip_integration_credentials;
use serde_json::Value;
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::Command;

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let as_path = Path::new(trimmed);
    if as_path.components().count() > 1 {
        if as_path.is_file() {
            return Some(as_path.to_path_buf());
        }
        return None;
    }
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn latest_nvm_bin(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home.join(".nvm/versions/node"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let version = name
                .to_str()?
                .strip_prefix('v')?
                .split('.')
                .map(|part| part.parse::<u32>().ok())
                .collect::<Option<Vec<_>>>()?;
            Some((version, entry.path().join("bin")))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, bin)| bin)
}

/// why: a worker service starts with a fixed `PATH` that no shell profile has added Node to.
fn node_manager_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = latest_nvm_bin(home).into_iter().collect();
    dirs.extend(
        [
            ".local/share/fnm/aliases/default/bin",
            ".fnm/aliases/default/bin",
            "Library/Application Support/fnm/aliases/default/bin",
            ".volta/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            "n/bin",
            ".npm-global/bin",
        ]
        .map(|dir| home.join(dir)),
    );
    dirs.retain(|dir| dir.is_dir());
    dirs
}

/// why: `npx` is a `#!/usr/bin/env node` script, so finding it is not enough to run it.
fn path_with_node_dirs(home: &Path, base: Option<OsString>) -> OsString {
    let base = base.unwrap_or_default();
    let mut dirs: Vec<PathBuf> = env::split_paths(&base)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    for dir in node_manager_bin_dirs(home) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    env::join_paths(dirs).unwrap_or_else(|e| {
        eprintln!("[providers] cannot add Node folders to PATH: {e}");
        base
    })
}

pub(crate) fn child_path() -> OsString {
    let base = crate::locate::augmented_path_os();
    match dirs::home_dir() {
        Some(home) => path_with_node_dirs(&home, Some(base)),
        None => base,
    }
}

fn find_in_home(home: &Path, name: &str) -> Option<PathBuf> {
    [".local/bin", ".bun/bin", ".cargo/bin"]
        .map(|dir| home.join(dir))
        .into_iter()
        .chain(node_manager_bin_dirs(home))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

pub(crate) fn find_installed(name: &str) -> Option<PathBuf> {
    if let Some(p) = find_in_path(name) {
        return Some(p);
    }
    let system: &[&str] = if cfg!(target_os = "macos") {
        &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
    } else {
        &["/usr/local/bin", "/usr/bin"]
    };
    system
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| candidate.is_file())
        .or_else(|| find_in_home(&dirs::home_dir()?, name))
}

pub fn resolve_antigravity_cli(settings: &AppSettings) -> Option<PathBuf> {
    let custom = settings.antigravity_cli_path.trim();
    let bin_name = if custom.is_empty() { "agy" } else { custom };
    if let Some(p) = find_in_path(bin_name) {
        return Some(p);
    }
    let mut fallbacks = Vec::new();
    #[cfg(target_os = "macos")]
    fallbacks.push(PathBuf::from("/opt/homebrew/bin/agy"));
    fallbacks.push(PathBuf::from("/usr/local/bin/agy"));
    fallbacks.push(PathBuf::from("/usr/bin/agy"));
    if let Some(home) = dirs::home_dir() {
        fallbacks.push(home.join(".local/bin/agy"));
        fallbacks.push(home.join(".bun/bin/agy"));
        fallbacks.push(home.join(".cargo/bin/agy"));
        fallbacks.push(home.join(".antigravity/bin/agy"));
        fallbacks.push(home.join(".gemini/antigravity/bin/agy"));
    }
    fallbacks.into_iter().find(|cand| cand.is_file())
}

pub async fn run_version_check(bin: &Path) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.env("PATH", child_path())
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let fut = cmd.output();
    let out = tokio::time::timeout(Duration::from_secs(4), fut)
        .await
        .map_err(|_| "Timed out after 4s checking CLI version".to_string())?
        .map_err(|e| format!("Failed to spawn CLI: {e}"))?;
    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let ver = if !stdout.is_empty() { stdout } else { stderr };
        Ok(ver.lines().next().unwrap_or("ok").trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("CLI exited with status {}", out.status)
        } else {
            stderr
        })
    }
}


pub(super) fn validate_explicit_working_dir(working_dir: Option<&str>) -> Result<(), String> {
    if let Some(d) = working_dir {
        let trimmed = d.trim();
        if !trimmed.is_empty() && !Path::new(trimmed).is_dir() {
            return Err(format!("Working directory does not exist: {}", trimmed));
        }
    }
    Ok(())
}


// The CLI prefers these over the subscription OAuth login, which would silently bill API credit.
pub(super) const CLAUDE_API_BILLING_ENV_VARS: [&str; 2] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

pub fn resolve_claude_cli(settings: &AppSettings) -> Option<PathBuf> {
    let custom = settings.claude_cli_path.trim();
    let bin_name = if custom.is_empty() { "claude" } else { custom };
    find_installed(bin_name).or_else(|| {
        let local = dirs::home_dir()?.join(".claude/local/claude");
        local.is_file().then_some(local)
    })
}

pub fn resolve_claude_code_executable_env(settings: &AppSettings) -> Option<PathBuf> {
    let bin = resolve_claude_cli(settings)?;
    if let Some(ext) = bin.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat") {
            return None;
        }
    }
    Some(bin)
}

pub(crate) fn use_claude_subscription(cmd: &mut std::process::Command) {
    strip_integration_credentials(cmd);
    for var in CLAUDE_API_BILLING_ENV_VARS {
        cmd.env_remove(var);
    }
}

pub(super) fn claude_command(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    use_claude_subscription(cmd.as_std_mut());
    cmd.env("PATH", child_path());
    cmd
}

pub(super) fn apply_claude_acp_env(cmd: &mut Command, settings: &AppSettings) {
    strip_integration_credentials(cmd.as_std_mut());
    for var in CLAUDE_API_BILLING_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.env("PATH", child_path());
    if let Some(claude_bin) = resolve_claude_code_executable_env(settings) {
        cmd.env("CLAUDE_CODE_EXECUTABLE", claude_bin);
    }
}


pub fn default_antigravity_permission_modes() -> Vec<ProviderPermissionModeOption> {
    vec![
        ProviderPermissionModeOption {
            id: "default".to_string(),
            name: "Default".to_string(),
            description: "Ask before edits and commands, per your permission settings.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "accept-edits".to_string(),
            name: "Accept edits".to_string(),
            description: "Approve file edits in the workspace without asking.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "auto".to_string(),
            name: "Auto".to_string(),
            description: "Approve edits and safe commands; ask before irreversible actions."
                .to_string(),
        },
        ProviderPermissionModeOption {
            id: "plan".to_string(),
            name: "Plan".to_string(),
            description: "Plan carefully before executing a task.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "bypass".to_string(),
            name: "Turbo".to_string(),
            description: "Auto-approve all edits and commands without asking.".to_string(),
        },
    ]
}

pub fn default_claude_permission_modes() -> Vec<ProviderPermissionModeOption> {
    vec![
        ProviderPermissionModeOption {
            id: "default".to_string(),
            name: "Default".to_string(),
            description: "Ask before edits and commands.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "acceptEdits".to_string(),
            name: "Accept edits".to_string(),
            description: "Auto-approve file edits in the workspace.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "auto".to_string(),
            name: "Auto".to_string(),
            description: "Auto-approve safe actions; ask before risky ones.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "plan".to_string(),
            name: "Plan".to_string(),
            description: "Plan carefully without making edits.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "dontAsk".to_string(),
            name: "Don't ask".to_string(),
            description: "Deny tools that would prompt instead of asking.".to_string(),
        },
        ProviderPermissionModeOption {
            id: "bypassPermissions".to_string(),
            name: "Bypass permissions".to_string(),
            description: "Skip all permission prompts.".to_string(),
        },
    ]
}


pub(super) async fn send_jsonrpc(stdin: &mut tokio::process::ChildStdin, msg: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(msg).map_err(|e| format!("Serialize JSON-RPC: {e}"))?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Write to ACP stdin failed: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Flush ACP stdin failed: {e}"))?;
    Ok(())
}

pub(super) fn jsonrpc_id_matches(v: &Value, expected: u64) -> bool {
    v.get("id").and_then(|id| id.as_u64()) == Some(expected)
        || v.get("id").and_then(|id| id.as_i64()) == Some(expected as i64)
}


pub(super) async fn read_acp_response(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    expected_id: u64,
    timeout: Duration,
) -> Result<Value, String> {
    tokio::time::timeout(timeout, async {
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if jsonrpc_id_matches(&v, expected_id) {
                return Ok(v);
            }
        }
        Err("Antigravity ACP process ended unexpectedly".to_string())
    })
    .await
    .map_err(|_| format!("Timed out waiting for ACP response (id={expected_id})"))?
}


pub(super) fn resolve_claude_acp_command() -> Option<(PathBuf, Vec<String>)> {
    if let Some(npx) = find_installed("npx") {
        return Some((
            npx,
            vec![
                "-y".to_string(),
                "@agentclientprotocol/claude-agent-acp".to_string(),
            ],
        ));
    }
    if let Some(bunx) = find_installed("bunx") {
        return Some((
            bunx,
            vec!["@agentclientprotocol/claude-agent-acp".to_string()],
        ));
    }
    None
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test setup")]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn npx_installed_with_nvm_is_found_and_runs_from_a_service_path() {
        let home = env::temp_dir().join(format!("roger_runtime_nvm_{}", uuid::Uuid::new_v4()));
        for version in ["v9.11.2", "v22.12.1"] {
            let bin = home.join(".nvm/versions/node").join(version).join("bin");
            script(&bin.join("node"), &format!("#!/bin/sh\necho {version}\n"));
            script(&bin.join("npx"), "#!/usr/bin/env node\n");
        }

        let npx = find_in_home(&home, "npx").unwrap();
        // why: `/usr/bin` can hold the machine's own Node, which would run instead.
        let service_path = home.join("service-bin");
        let out = std::process::Command::new(&npx)
            .env("PATH", path_with_node_dirs(&home, Some(service_path.into())))
            .output()
            .unwrap();
        std::fs::remove_dir_all(&home).unwrap();

        assert!(npx.ends_with(".nvm/versions/node/v22.12.1/bin/npx"));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "v22.12.1");
    }
}
