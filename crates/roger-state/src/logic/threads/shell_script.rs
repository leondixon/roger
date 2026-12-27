use super::task_run_helpers::{RunStatus, RunTone};
use super::text::non_empty;
use roger_protocol::OrchArtifact;

const SHELL_EXTENSIONS: [&str; 4] = [".sh", ".bash", ".zsh", ".command"];
const SHELLS: [&str; 6] = ["bash", "zsh", "sh", "dash", "ksh", "fish"];

pub fn has_shell_script_extension(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SHELL_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

pub fn detect_shell_shebang(content: &str) -> Option<&'static str> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let line = content.split('\n').next()?.trim();
    let mut words = line.strip_prefix("#!")?.split_whitespace();
    let base_name = |word: &str| {
        word.rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let mut program = base_name(words.next()?);
    if program == "env" {
        program = base_name(words.find(|word| !word.starts_with('-'))?);
    }
    SHELLS.into_iter().find(|shell| *shell == program)
}

pub fn is_shell_script_artifact(artifact: &OrchArtifact, loaded_content: Option<&str>) -> bool {
    matches!(artifact.kind.as_str(), "doc" | "spec")
        && (has_shell_script_extension(&artifact.title)
            || artifact
                .path
                .as_deref()
                .is_some_and(has_shell_script_extension)
            || loaded_content
                .or(artifact.content.as_deref())
                .and_then(detect_shell_shebang)
                .is_some())
}

pub fn resolve_shell_interpreter(content: &str, path_or_title: &str) -> &'static str {
    detect_shell_shebang(content).unwrap_or_else(|| {
        let name = path_or_title.trim().to_ascii_lowercase();
        if name.ends_with(".zsh") {
            "zsh"
        } else {
            "bash"
        }
    })
}

pub fn shell_quote_arg(arg: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "_./:@%+=,-".contains(c);
    if !arg.is_empty() && arg.chars().all(is_plain) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

pub fn build_manual_run_command(disk_path: Option<&str>, interpreter: &str) -> Option<String> {
    let path = non_empty(disk_path)?;
    let shell = SHELLS
        .into_iter()
        .find(|shell| *shell == interpreter)
        .unwrap_or("bash");
    Some(format!("{shell} {}", shell_quote_arg(path)))
}

fn home_relative(path: &str) -> Option<&str> {
    let in_home = path
        .strip_prefix("/Users/")
        .or_else(|| path.strip_prefix("/home/"))?;
    let user_len = in_home.find('/').unwrap_or(in_home.len());
    (user_len > 0).then(|| &in_home[user_len..])
}

pub fn format_cwd_short(cwd: &str) -> String {
    let normalized = cwd.trim().replace('\\', "/");
    let home = home_relative(&normalized);
    let parts: Vec<_> = home
        .unwrap_or(&normalized)
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let tail = parts[parts.len().saturating_sub(2)..].join("/");
    match home {
        Some(_) if parts.is_empty() => "~".into(),
        Some(_) if parts.len() <= 2 => format!("~/{tail}"),
        Some(_) => format!("~/…/{tail}"),
        None if parts.len() <= 2 => normalized,
        None => format!("…/{tail}"),
    }
}

pub fn format_cwd_source_label(source: &str) -> &'static str {
    match source {
        "helium" => "Selected by Helium",
        "workspace" => "Task workspace",
        "explicit" => "Custom directory",
        "home" => "Home directory",
        _ => "Working directory",
    }
}

pub fn format_script_exit_status(status: &str, exit_code: Option<i32>) -> RunStatus {
    match exit_code {
        _ if status == "running" => RunStatus::new(RunTone::Running, "Running"),
        Some(0) => RunStatus::new(RunTone::Success, "✓ Exited 0"),
        Some(code) => RunStatus::new(RunTone::Error, format!("✗ Exited {code}")),
        None => RunStatus::new(RunTone::Error, "Exited"),
    }
}
