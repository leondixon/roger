use super::task_run_helpers::{RunStatus, RunTone};
use super::text::non_empty;
use roger_protocol::OrchArtifact;

const SHELL_EXTENSIONS: [&str; 4] = [".sh", ".bash", ".zsh", ".command"];
const SHELLS: [&str; 6] = ["bash", "zsh", "sh", "dash", "ksh", "fish"];

pub fn has_shell_script_extension(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SHELL_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// The shell named by a leading `#!` line, or None when it names anything else.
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

/// Whether an artifact is a script that can be run. `loaded_content` is its text when that was
/// fetched separately.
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

/// A command to copy and run by hand, like `bash '/path/to/my script.sh'`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_shell_script_extensions() {
        for name in [
            "set-staging-keys.sh",
            "/tmp/scripts/deploy.SH",
            "setup.bash",
            "env.zsh",
            "launch.command ",
        ] {
            assert!(has_shell_script_extension(name), "{name}");
        }
        for name in ["README.md", "index.ts", ""] {
            assert!(!has_shell_script_extension(name), "{name}");
        }
    }

    #[test]
    fn reads_direct_and_env_shebangs() {
        for (content, shell) in [
            ("#!/usr/bin/env bash\nset -e", Some("bash")),
            ("#!/bin/sh\necho hi", Some("sh")),
            ("#!/bin/zsh -e\r\necho hi", Some("zsh")),
            (
                "\u{feff}#!/usr/bin/env -S bash -euo pipefail\necho ok",
                Some("bash"),
            ),
            ("#!/usr/bin/env python3\nprint(1)", None),
            ("#!/usr/bin/env node\nconsole.log(1)", None),
            ("#!/usr/bin/env", None),
            ("#!", None),
            ("# Markdown heading\nBody", None),
            ("", None),
        ] {
            assert_eq!(detect_shell_shebang(content), shell, "{content:?}");
        }
    }

    #[test]
    fn only_docs_and_specs_can_be_scripts() {
        let is_script = |kind: &str,
                         title: &str,
                         path: Option<&str>,
                         content: Option<&str>,
                         loaded| {
            let value = json!({ "id": "a", "kind": kind, "title": title, "path": path, "content": content });
            is_shell_script_artifact(&serde_json::from_value(value).unwrap(), loaded)
        };
        assert!(is_script("doc", "set-staging-keys.sh", None, None, None));
        assert!(is_script(
            "doc",
            "Keys",
            Some("/tmp/set-staging-keys.sh"),
            None,
            None
        ));
        let inline = Some("#!/usr/bin/env bash\nread -r -s -p \"Key: \" K\n");
        assert!(is_script("doc", "Rotate keys helper", None, inline, None));
        let loaded = Some("#!/bin/zsh\necho ok\n");
        assert!(is_script(
            "spec",
            "Helper",
            Some("scripts/helper"),
            None,
            loaded
        ));
        let spec = Some("# Spec\nDetails");
        assert!(!is_script(
            "spec",
            "Spec: Auth Flow",
            Some("docs/spec.md"),
            spec,
            None
        ));
        let bash = Some("#!/bin/bash\n");
        assert!(!is_script(
            "mockup",
            "preview.sh",
            Some("preview.sh"),
            bash,
            None
        ));
    }

    #[test]
    fn picks_the_shebang_then_the_extension_then_bash() {
        assert_eq!(
            resolve_shell_interpreter("#!/bin/zsh\necho 1", "run.sh"),
            "zsh"
        );
        assert_eq!(resolve_shell_interpreter("echo 1", "setup.zsh"), "zsh");
        assert_eq!(resolve_shell_interpreter("echo 1", "setup.sh"), "bash");
    }

    #[test]
    fn quotes_paths_with_spaces_and_quotes() {
        assert_eq!(
            shell_quote_arg("/tmp/simple-script.sh"),
            "/tmp/simple-script.sh"
        );
        assert_eq!(
            shell_quote_arg("/tmp/my 'weird' script.sh"),
            r"'/tmp/my '\''weird'\'' script.sh'"
        );
        assert_eq!(shell_quote_arg(""), "''");
        let command = |path, shell| build_manual_run_command(path, shell);
        assert_eq!(
            command(Some("/tmp/a b.sh"), "bash").unwrap(),
            "bash '/tmp/a b.sh'"
        );
        assert_eq!(
            command(Some("/tmp/a.sh"), "evil;rm").unwrap(),
            "bash /tmp/a.sh"
        );
        assert_eq!(command(None, "bash"), None);
        assert_eq!(command(Some(" "), "bash"), None);
    }

    #[test]
    fn shortens_the_working_folder() {
        for (cwd, short) in [
            ("/Users/alice", "~"),
            ("/home/alice/", "~"),
            ("/Users/alice/code/monorepo", "~/code/monorepo"),
            ("/Users/alice/a/b/c/monorepo", "~/…/c/monorepo"),
            ("/var/tmp/a/b/c", "…/b/c"),
            ("/var/tmp", "/var/tmp"),
            (r"C:\work\a\b", "…/a/b"),
            ("/Users/", "/Users/"),
            (" ", ""),
        ] {
            assert_eq!(format_cwd_short(cwd), short, "{cwd}");
        }
    }

    #[test]
    fn names_how_the_working_folder_was_chosen() {
        assert_eq!(format_cwd_source_label("helium"), "Selected by Helium");
        assert_eq!(format_cwd_source_label("workspace"), "Task workspace");
        assert_eq!(format_cwd_source_label(""), "Working directory");
    }

    #[test]
    fn tells_a_clean_exit_from_a_failed_one() {
        for (status, code, tone, label) in [
            ("running", None, RunTone::Running, "Running"),
            ("exited", Some(0), RunTone::Success, "✓ Exited 0"),
            ("exited", Some(1), RunTone::Error, "✗ Exited 1"),
            ("exited", Some(130), RunTone::Error, "✗ Exited 130"),
            ("exited", None, RunTone::Error, "Exited"),
        ] {
            assert_eq!(
                format_script_exit_status(status, code),
                RunStatus::new(tone, label)
            );
        }
    }
}
