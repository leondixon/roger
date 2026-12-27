use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

pub const LAUNCHD_LABEL: &str = "com.roger.worker";

pub fn plist_path_for(label: &str) -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "Could not determine home directory".to_string())?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{label}.plist")))
}

pub fn plist_path() -> Result<PathBuf, String> {
    plist_path_for(LAUNCHD_LABEL)
}

pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn launchd_path_env() -> String {
    let mut parts = vec!["/opt/homebrew/bin".to_string(), "/usr/local/bin".to_string()];
    if let Some(home) = dirs::home_dir() {
        let h = home.to_string_lossy();
        parts.push(format!("{h}/.local/bin"));
        parts.push(format!("{h}/.bun/bin"));
        parts.push(format!("{h}/.antigravity/bin"));
        parts.push(format!("{h}/.gemini/antigravity/bin"));
    }
    parts.push("/usr/bin".to_string());
    parts.push("/bin".to_string());
    parts.join(":")
}

pub fn render_launchd_plist(binary_path: &Path, config_path: &Path, logs_dir: &Path) -> String {
    let bin = xml_escape(&binary_path.to_string_lossy());
    let cfg = xml_escape(&config_path.to_string_lossy());
    let out_log = xml_escape(&logs_dir.join("worker.out.log").to_string_lossy());
    let err_log = xml_escape(&logs_dir.join("worker.err.log").to_string_lossy());
    let path_env = xml_escape(&launchd_path_env());
    let label = xml_escape(LAUNCHD_LABEL);

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{bin}</string>
    <string>worker</string>
    <string>serve</string>
    <string>--config</string>
    <string>{cfg}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>{path_env}</string>
  </dict>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#
    )
}

#[cfg(target_os = "macos")]
fn gui_domain() -> String {
    let uid = unsafe { libc::geteuid() };
    format!("gui/{uid}")
}

pub fn install_launchd_plist(
    label: &str,
    plist_xml: &str,
    logs_dir: &Path,
) -> Result<PathBuf, String> {
    if !cfg!(target_os = "macos") {
        return Err("launchd service installation is only supported on macOS".to_string());
    }
    let path = plist_path_for(label)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    fs::create_dir_all(logs_dir).map_err(|e| format!("create {}: {e}", logs_dir.display()))?;

    let tmp = path.with_extension(format!("plist.tmp-{}", std::process::id()));
    fs::write(&tmp, plist_xml)
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|e| format!("write {}: {e}", path.display()))?;

    #[cfg(target_os = "macos")]
    {
        let domain = gui_domain();
        let path_str = path.to_string_lossy().to_string();
        let _ = Command::new("launchctl")
            .args(["bootout", &domain, &path_str])
            .output();
        let bootstrap = Command::new("launchctl")
            .args(["bootstrap", &domain, &path_str])
            .output()
            .map_err(|e| format!("run launchctl bootstrap: {e}"))?;
        if !bootstrap.status.success() {
            let load = Command::new("launchctl")
                .args(["load", "-w", &path_str])
                .output()
                .map_err(|e| format!("run launchctl load: {e}"))?;
            if !load.status.success() {
                let err1 = String::from_utf8_lossy(&bootstrap.stderr).trim().to_string();
                let err2 = String::from_utf8_lossy(&load.stderr).trim().to_string();
                return Err(format!("launchctl failed: bootstrap={err1}; load={err2}"));
            }
        }
    }

    Ok(path)
}

pub fn install_launchd_service(
    binary_path: &Path,
    config_path: &Path,
    logs_dir: &Path,
) -> Result<PathBuf, String> {
    let plist_xml = render_launchd_plist(binary_path, config_path, logs_dir);
    install_launchd_plist(LAUNCHD_LABEL, &plist_xml, logs_dir)
}

pub fn uninstall_launchd_service_for(label: &str) -> Result<bool, String> {
    let path = plist_path_for(label)?;
    if !path.exists() {
        return Ok(false);
    }

    #[cfg(target_os = "macos")]
    {
        let domain = gui_domain();
        let path_str = path.to_string_lossy().to_string();
        let _ = Command::new("launchctl")
            .args(["bootout", &domain, &path_str])
            .output();
        let _ = Command::new("launchctl")
            .args(["unload", "-w", &path_str])
            .output();
    }

    fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
    Ok(true)
}

pub fn uninstall_launchd_service() -> Result<bool, String> {
    uninstall_launchd_service_for(LAUNCHD_LABEL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_plist_with_escaped_paths_and_required_keys() {
        let bin = Path::new("/Applications/Roger & Dev/roger-backend");
        let cfg = Path::new("/Users/test/<cfg>/config.json");
        let logs = Path::new("/Users/test/logs");
        let xml = render_launchd_plist(bin, cfg, logs);

        assert!(xml.contains("<string>com.roger.worker</string>"));
        assert!(xml.contains("<string>/Applications/Roger &amp; Dev/roger-backend</string>"));
        assert!(xml.contains("<string>worker</string>"));
        assert!(xml.contains("<string>serve</string>"));
        assert!(xml.contains("<string>--config</string>"));
        assert!(xml.contains("<string>/Users/test/&lt;cfg&gt;/config.json</string>"));
        assert!(xml.contains("<key>RunAtLoad</key>"));
        assert!(xml.contains("<key>SuccessfulExit</key>\n    <false/>"));
        assert!(xml.contains("/opt/homebrew/bin"));
        assert!(xml.contains("/usr/local/bin"));
        assert!(xml.contains(".local/bin"));
        assert!(xml.contains(".bun/bin"));
        assert!(xml.contains(".antigravity/bin"));
        assert!(xml.contains(".gemini/antigravity/bin"));
        assert!(xml.contains("worker.out.log"));
        assert!(xml.contains("worker.err.log"));
    }

    #[test]
    fn xml_escape_handles_all_special_characters() {
        assert_eq!(xml_escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&apos;f");
    }
}
