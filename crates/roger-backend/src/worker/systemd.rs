use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;

pub const SYSTEMD_WORKER_UNIT: &str = "roger-worker.service";
pub const SYSTEMD_HUB_UNIT: &str = "roger-hub.service";
pub const LINGER_HINT: &str =
    "Tip: run `loginctl enable-linger $USER` so the user service stays running when nobody is logged in.";

pub fn unit_path_for(unit_name: &str) -> Result<PathBuf, String> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = dirs::home_dir();
    unit_path_for_with_env(unit_name, xdg.as_deref(), home.as_deref())
}

fn unit_path_for_with_env(
    unit_name: &str,
    xdg_config_home: Option<&OsStr>,
    home_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let config_base = match xdg_config_home.filter(|v| !v.is_empty()) {
        Some(xdg) => PathBuf::from(xdg),
        None => {
            let home =
                home_dir.ok_or_else(|| "Could not determine home directory".to_string())?;
            home.join(".config")
        }
    };
    Ok(config_base.join("systemd").join("user").join(unit_name))
}

pub fn worker_unit_path() -> Result<PathBuf, String> {
    unit_path_for(SYSTEMD_WORKER_UNIT)
}

pub fn hub_unit_path() -> Result<PathBuf, String> {
    unit_path_for(SYSTEMD_HUB_UNIT)
}

pub fn systemd_path_env() -> String {
    systemd_path_env_for_home(dirs::home_dir().as_deref())
}

fn systemd_path_env_for_home(home: Option<&Path>) -> String {
    let mut parts = Vec::new();
    if let Some(home) = home {
        let h = home.to_string_lossy();
        parts.push(format!("{h}/.local/bin"));
        parts.push(format!("{h}/.bun/bin"));
        parts.push(format!("{h}/.cargo/bin"));
    }
    parts.push("/usr/local/bin".to_string());
    parts.push("/usr/bin".to_string());
    parts.push("/bin".to_string());
    parts.join(":")
}

pub fn quote_systemd_arg(arg: &str) -> String {
    let needs_quoting = arg.is_empty()
        || arg
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\'));
    if !needs_quoting {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn format_environment_path(path_env: &str) -> String {
    let assignment = format!("PATH={path_env}");
    let needs_quoting = assignment
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\'));
    if needs_quoting {
        format!("Environment={}", quote_systemd_arg(&assignment))
    } else {
        format!("Environment={assignment}")
    }
}

pub fn render_systemd_unit(description: &str, exec_start: &str) -> String {
    render_systemd_unit_with_path(description, exec_start, &systemd_path_env())
}

pub fn render_systemd_unit_with_path(
    description: &str,
    exec_start: &str,
    path_env: &str,
) -> String {
    let env_line = format_environment_path(path_env);
    // why: at boot the Tailscale address may not exist yet, so the service must keep retrying the bind.
    format!(
        "[Unit]\n\
         Description={description}\n\
         After=network-online.target\n\
         StartLimitIntervalSec=0\n\
         \n\
         [Service]\n\
         ExecStart={exec_start}\n\
         {env_line}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         RestartForceExitStatus=75\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

pub fn render_worker_unit(binary_path: &Path, config_path: &Path) -> String {
    let bin = quote_systemd_arg(&binary_path.to_string_lossy());
    let cfg = quote_systemd_arg(&config_path.to_string_lossy());
    render_systemd_unit("Roger worker", &format!("{bin} worker serve --config {cfg}"))
}

#[cfg(test)]
fn render_worker_unit_with_path(
    binary_path: &Path,
    config_path: &Path,
    path_env: &str,
) -> String {
    let bin = quote_systemd_arg(&binary_path.to_string_lossy());
    let cfg = quote_systemd_arg(&config_path.to_string_lossy());
    let exec_start = format!("{bin} worker serve --config {cfg}");
    render_systemd_unit_with_path("Roger worker", &exec_start, path_env)
}

pub fn render_hub_unit(binary_path: &Path, config_path: &Path) -> String {
    let bin = quote_systemd_arg(&binary_path.to_string_lossy());
    let cfg = quote_systemd_arg(&config_path.to_string_lossy());
    render_systemd_unit("Roger hub", &format!("{bin} hub serve --config {cfg}"))
}

#[cfg(test)]
fn render_hub_unit_with_path(
    binary_path: &Path,
    config_path: &Path,
    path_env: &str,
) -> String {
    let bin = quote_systemd_arg(&binary_path.to_string_lossy());
    let cfg = quote_systemd_arg(&config_path.to_string_lossy());
    let exec_start = format!("{bin} hub serve --config {cfg}");
    render_systemd_unit_with_path("Roger hub", &exec_start, path_env)
}

#[cfg(target_os = "linux")]
fn run_systemctl(args: &[&str]) -> Result<(), String> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .map_err(|e| format!("run systemctl {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("systemctl {} failed: {stderr}", args.join(" ")));
    }
    Ok(())
}

pub fn install_systemd_unit(unit_name: &str, unit_content: &str) -> Result<PathBuf, String> {
    if !cfg!(target_os = "linux") {
        return Err("systemd service installation is only supported on Linux".to_string());
    }
    let path = unit_path_for(unit_name)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }

    let file_name = path
        .file_name()
        .ok_or_else(|| format!("invalid unit path {}", path.display()))?
        .to_string_lossy();
    let tmp = path.with_file_name(format!("{file_name}.tmp-{}", std::process::id()));
    fs::write(&tmp, unit_content)
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|e| format!("write {}: {e}", path.display()))?;

    #[cfg(target_os = "linux")]
    {
        run_systemctl(&["--user", "daemon-reload"])?;
        let is_active = Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", unit_name])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if is_active {
            run_systemctl(&["--user", "enable", unit_name])?;
            run_systemctl(&["--user", "restart", unit_name])?;
        } else {
            run_systemctl(&["--user", "enable", "--now", unit_name])?;
        }
    }

    Ok(path)
}

pub fn install_worker_service(binary_path: &Path, config_path: &Path) -> Result<PathBuf, String> {
    let unit = render_worker_unit(binary_path, config_path);
    install_systemd_unit(SYSTEMD_WORKER_UNIT, &unit)
}

pub fn install_hub_service(binary_path: &Path, config_path: &Path) -> Result<PathBuf, String> {
    let unit = render_hub_unit(binary_path, config_path);
    install_systemd_unit(SYSTEMD_HUB_UNIT, &unit)
}

pub fn uninstall_systemd_unit(unit_name: &str) -> Result<bool, String> {
    let path = unit_path_for(unit_name)?;
    if !path.exists() {
        return Ok(false);
    }

    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", unit_name])
            .output();
    }

    fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;

    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
    }

    Ok(true)
}

pub fn uninstall_worker_service() -> Result<bool, String> {
    uninstall_systemd_unit(SYSTEMD_WORKER_UNIT)
}

pub fn uninstall_hub_service() -> Result<bool, String> {
    uninstall_systemd_unit(SYSTEMD_HUB_UNIT)
}

pub fn is_running_under_systemd() -> bool {
    std::env::var_os("INVOCATION_ID").is_some()
}

#[cfg_attr(
    all(not(target_os = "linux"), not(test)),
    expect(dead_code, reason = "used on Linux and in unit tests")
)]
pub fn is_active_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "active" | "reloading" | "activating" | "deactivating"
    )
}

#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "called from SystemHost on Linux")
)]
pub fn systemd_unit_active(unit_name: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "show", "-p", "ActiveState", "--value", unit_name])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .is_some_and(|out| is_active_state(&String::from_utf8_lossy(&out.stdout)))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = unit_name;
        false
    }
}

#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "called from SystemHost on Linux")
)]
pub fn remove_systemd_unit(unit_name: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", unit_name])
            .output();
    }
    let path = unit_path_for(unit_name)?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("remove {}: {e}", path.display())),
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let _ = Command::new("systemctl")
            .args(["--user", "stop", unit_name])
            .output();
        let _ = Command::new("systemctl")
            .args(["--user", "reset-failed", unit_name])
            .output();
    }
    Ok(())
}

#[cfg_attr(
    all(not(target_os = "linux"), not(test)),
    expect(dead_code, reason = "used on Linux and in unit tests")
)]
pub fn parse_linger_output(stdout: &str) -> Option<bool> {
    match stdout.trim().to_ascii_lowercase().as_str() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "called from SystemHost on Linux")
)]
pub fn linger_enabled() -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty());
        if user
            .as_deref()
            .is_some_and(|u| Path::new("/var/lib/systemd/linger").join(u).exists())
        {
            return Some(true);
        }
        let mut cmd = Command::new("loginctl");
        cmd.arg("show-user");
        if let Some(ref user) = user {
            cmd.arg(user);
        }
        cmd.args(["-p", "Linger", "--value"]);
        let output = cmd.output().ok()?;
        if !output.status.success() {
            return None;
        }
        parse_linger_output(&String::from_utf8_lossy(&output.stdout))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_worker_unit_with_expected_sections_and_fields() {
        let unit = render_worker_unit_with_path(
            Path::new("/usr/local/bin/roger-backend"),
            Path::new("/home/alice/.config/roger-worker/config.json"),
            "/home/alice/.local/bin:/usr/local/bin:/usr/bin:/bin",
        );

        let expected = "[Unit]\n\
            Description=Roger worker\n\
            After=network-online.target\n\
            StartLimitIntervalSec=0\n\
            \n\
            [Service]\n\
            ExecStart=/usr/local/bin/roger-backend worker serve --config /home/alice/.config/roger-worker/config.json\n\
            Environment=PATH=/home/alice/.local/bin:/usr/local/bin:/usr/bin:/bin\n\
            Restart=on-failure\n\
            RestartSec=5\n\
            RestartForceExitStatus=75\n\
            \n\
            [Install]\n\
            WantedBy=default.target\n";

        assert_eq!(unit, expected);
    }

    #[test]
    fn renders_hub_unit_with_expected_command() {
        let unit = render_hub_unit_with_path(
            Path::new("/usr/local/bin/roger-backend"),
            Path::new("/home/alice/.config/roger-hub/config.json"),
            "/usr/local/bin:/usr/bin:/bin",
        );

        assert!(unit.contains("Description=Roger hub\n"));
        assert!(unit.contains(
            "ExecStart=/usr/local/bin/roger-backend hub serve --config /home/alice/.config/roger-hub/config.json\n"
        ));
        assert!(unit.contains("Restart=on-failure\n"));
        assert!(unit.contains("StartLimitIntervalSec=0\n\n[Service]\n"));
        assert!(unit.contains("RestartSec=5\n"));
        assert!(unit.contains("RestartForceExitStatus=75\n"));
        assert!(unit.contains("WantedBy=default.target\n"));
    }

    #[test]
    fn quotes_paths_with_spaces_and_special_chars_in_exec_start() {
        let unit = render_worker_unit_with_path(
            Path::new("/opt/My Apps/roger-backend"),
            Path::new("/home/alice/my \"config\"\\worker/config.json"),
            "/home/alice/my bin:/usr/bin:/bin",
        );

        assert!(unit.contains(
            "ExecStart=\"/opt/My Apps/roger-backend\" worker serve --config \"/home/alice/my \\\"config\\\"\\\\worker/config.json\"\n"
        ));
        assert!(unit.contains("Environment=\"PATH=/home/alice/my bin:/usr/bin:/bin\"\n"));
    }

    #[test]
    fn resolves_unit_path_respecting_xdg_config_home() {
        let custom = unit_path_for_with_env(
            SYSTEMD_WORKER_UNIT,
            Some(OsStr::new("/tmp/xdg-config")),
            Some(Path::new("/home/alice")),
        );
        assert_eq!(
            custom,
            Ok(PathBuf::from(
                "/tmp/xdg-config/systemd/user/roger-worker.service"
            ))
        );

        let empty_xdg = unit_path_for_with_env(
            SYSTEMD_HUB_UNIT,
            Some(OsStr::new("")),
            Some(Path::new("/home/alice")),
        );
        assert_eq!(
            empty_xdg,
            Ok(PathBuf::from(
                "/home/alice/.config/systemd/user/roger-hub.service"
            ))
        );

        let unset_xdg = unit_path_for_with_env(
            SYSTEMD_WORKER_UNIT,
            None,
            Some(Path::new("/home/alice")),
        );
        assert_eq!(
            unset_xdg,
            Ok(PathBuf::from(
                "/home/alice/.config/systemd/user/roger-worker.service"
            ))
        );

        let missing_home = unit_path_for_with_env(SYSTEMD_WORKER_UNIT, None, None);
        assert!(missing_home.is_err());
    }

    #[test]
    fn builds_linux_path_env_with_home_entries() {
        let path = systemd_path_env_for_home(Some(Path::new("/home/alice")));
        assert_eq!(
            path,
            "/home/alice/.local/bin:/home/alice/.bun/bin:/home/alice/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
        );

        let without_home = systemd_path_env_for_home(None);
        assert_eq!(without_home, "/usr/local/bin:/usr/bin:/bin");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn install_rejects_non_linux() {
        let res = install_systemd_unit(SYSTEMD_WORKER_UNIT, "[Unit]\n");
        assert_eq!(
            res,
            Err("systemd service installation is only supported on Linux".to_string())
        );
    }

    #[test]
    fn classifies_systemd_active_states() {
        for state in [
            "active",
            "active\n",
            "  reloading  ",
            "activating",
            "deactivating",
            "ACTIVE",
        ] {
            assert!(is_active_state(state), "expected active for {state:?}");
        }
        for state in ["inactive", "failed", "", "   ", "unknown"] {
            assert!(!is_active_state(state), "expected inactive for {state:?}");
        }
    }

    #[test]
    fn parses_loginctl_linger_output() {
        assert_eq!(parse_linger_output("yes\n"), Some(true));
        assert_eq!(parse_linger_output("  YES  "), Some(true));
        assert_eq!(parse_linger_output("no\n"), Some(false));
        assert_eq!(parse_linger_output("No"), Some(false));
        assert_eq!(parse_linger_output(""), None);
        assert_eq!(parse_linger_output("maybe"), None);
    }
}
