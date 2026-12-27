use roger_backend_models::models::RunCommandSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunTargetSource {
    Worker,
    Project,
    Detected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedRunTarget {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_rel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub source: RunTargetSource,
    pub trusted: bool,
}

const MAX_RESOLVED_TARGETS: usize = 10;
const MAX_PKG_SCRIPTS: usize = 2;
const MAX_CARGO_BINS: usize = 5;
const MAX_TASK_RUNNER_TARGETS: usize = 2;

pub fn detect_manifest_run_targets(root: &Path) -> Vec<RunCommandSpec> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let mut push_unique = |spec: RunCommandSpec| {
        let key = (
            spec.command.trim().to_string(),
            spec.cwd_rel.as_deref().unwrap_or("").trim().to_string(),
        );
        if !key.0.is_empty() && seen.insert(key) {
            out.push(spec);
        }
    };

    for spec in detect_package_json_targets(root) {
        push_unique(spec);
    }
    for spec in detect_cargo_targets(root) {
        push_unique(spec);
    }
    for spec in detect_compose_targets(root) {
        push_unique(spec);
    }
    for spec in detect_make_and_just_targets(root) {
        push_unique(spec);
    }
    if root.join("go.mod").is_file() && root.join("main.go").is_file() {
        push_unique(RunCommandSpec {
            id: "detected-go".to_string(),
            label: "Go app".to_string(),
            command: "go run .".to_string(),
            cwd_rel: None,
            url: None,
        });
    }
    if root.join("manage.py").is_file() {
        push_unique(RunCommandSpec {
            id: "detected-django".to_string(),
            label: "Django server".to_string(),
            command: "python3 manage.py runserver".to_string(),
            cwd_rel: None,
            url: None,
        });
    }

    out
}

pub fn resolve_task_run_targets(
    worker_targets: &[RunCommandSpec],
    project_targets: &[RunCommandSpec],
    workspace_root: Option<&Path>,
) -> Vec<ResolvedRunTarget> {
    let project_keys: HashSet<(String, String)> = project_targets
        .iter()
        .filter_map(|item| {
            let cmd = item.command.trim();
            if cmd.is_empty() {
                return None;
            }
            let cwd = item.cwd_rel.as_deref().unwrap_or("").trim();
            Some((cmd.to_string(), cwd.to_string()))
        })
        .collect();

    let detected_targets = workspace_root
        .map(detect_manifest_run_targets)
        .unwrap_or_default();

    let mut seen_keys = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();

    let mut append = |items: &[RunCommandSpec], source: RunTargetSource| {
        let prefix = match source {
            RunTargetSource::Worker => "worker",
            RunTargetSource::Project => "project",
            RunTargetSource::Detected => "detected",
        };
        for (idx, item) in items.iter().enumerate() {
            if out.len() >= MAX_RESOLVED_TARGETS {
                return;
            }
            let command: String = item.command.trim().chars().take(512).collect();
            if command.is_empty() {
                continue;
            }
            let cwd_rel = item
                .cwd_rel
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(240).collect::<String>());
            let key = (
                command.clone(),
                cwd_rel.as_deref().unwrap_or("").to_string(),
            );
            if !seen_keys.insert(key.clone()) {
                continue;
            }
            let raw_label: String = item.label.trim().chars().take(120).collect();
            let label = if raw_label.is_empty() {
                command.chars().take(48).collect()
            } else {
                raw_label
            };
            let url = item
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .map(|s| s.chars().take(240).collect::<String>());
            let mut id: String = item.id.trim().chars().take(64).collect();
            if id.is_empty() || !seen_ids.insert(id.clone()) {
                id = format!("{prefix}-{}", idx + 1);
                let mut suffix = 2usize;
                while !seen_ids.insert(id.clone()) {
                    id = format!("{prefix}-{}-{suffix}", idx + 1);
                    suffix += 1;
                }
            }
            let trusted = matches!(source, RunTargetSource::Project) || project_keys.contains(&key);
            out.push(ResolvedRunTarget {
                id,
                label,
                command,
                cwd_rel,
                url,
                source,
                trusted,
            });
        }
    };

    append(worker_targets, RunTargetSource::Worker);
    append(project_targets, RunTargetSource::Project);
    append(&detected_targets, RunTargetSource::Detected);
    out
}

fn detect_package_json_targets(root: &Path) -> Vec<RunCommandSpec> {
    let pkg_path = root.join("package.json");
    let Ok(raw) = std::fs::read_to_string(&pkg_path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(scripts) = json.get("scripts").and_then(|v| v.as_object()) else {
        return Vec::new();
    };

    let runner = if root.join("bun.lock").is_file() || root.join("bun.lockb").is_file() {
        "bun run"
    } else if root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if root.join("yarn.lock").is_file() {
        "yarn"
    } else {
        "npm run"
    };

    let priorities = [
        ("dev", "Dev server"),
        ("start", "Start app"),
        ("preview", "Preview"),
        ("serve", "Serve"),
    ];
    let mut out = Vec::new();
    for (key, label) in priorities {
        if out.len() >= MAX_PKG_SCRIPTS {
            break;
        }
        let has_script = scripts
            .get(key)
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if has_script {
            out.push(RunCommandSpec {
                id: format!("detected-pkg-{key}"),
                label: label.to_string(),
                command: format!("{runner} {key}"),
                cwd_rel: None,
                url: None,
            });
        }
    }
    out
}

#[derive(Default)]
struct ParsedCargoManifest {
    package_name: Option<String>,
    workspace_members: Vec<String>,
    has_workspace: bool,
    bin_names: Vec<String>,
    has_bin_section: bool,
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_string(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        return Some(s[1..s.len() - 1].to_string());
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return Some(s[1..s.len() - 1].to_string());
    }
    None
}

fn extract_toml_array_strings(raw: &str) -> Vec<String> {
    let inner = raw
        .trim()
        .strip_prefix('[')
        .unwrap_or(raw)
        .rsplit_once(']')
        .map(|(before, _)| before)
        .unwrap_or(raw);
    inner
        .split(',')
        .filter_map(parse_toml_string)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_cargo_manifest(content: &str) -> ParsedCargoManifest {
    let mut parsed = ParsedCargoManifest::default();
    let mut section = String::new();
    let mut collecting_members = false;
    let mut members_buf = String::new();

    for raw_line in content.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if collecting_members {
            members_buf.push(' ');
            members_buf.push_str(line);
            if line.contains(']') {
                parsed.workspace_members = extract_toml_array_strings(&members_buf);
                collecting_members = false;
                members_buf.clear();
            }
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            section = line[2..line.len() - 2].trim().to_string();
            if section == "bin" {
                parsed.has_bin_section = true;
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            if section == "workspace" {
                parsed.has_workspace = true;
            }
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match section.as_str() {
            "package" if key == "name" => {
                if let Some(name) = parse_toml_string(val) {
                    if !name.trim().is_empty() {
                        parsed.package_name = Some(name.trim().to_string());
                    }
                }
            }
            "bin" if key == "name" => {
                if let Some(name) = parse_toml_string(val) {
                    if !name.trim().is_empty() {
                        parsed.bin_names.push(name.trim().to_string());
                    }
                }
            }
            "workspace" if key == "members" => {
                if val.starts_with('[') && val.contains(']') {
                    parsed.workspace_members = extract_toml_array_strings(val);
                } else if val.starts_with('[') {
                    collecting_members = true;
                    members_buf.clear();
                    members_buf.push_str(val);
                }
            }
            _ => {}
        }
    }
    parsed
}

fn expand_workspace_member(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let trimmed = pattern.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Some((prefix, suffix)) = trimmed.split_once('*') {
        let base = if prefix.is_empty() {
            root.to_path_buf()
        } else {
            root.join(prefix.trim_end_matches('/'))
        };
        let Ok(entries) = std::fs::read_dir(base) else {
            return Vec::new();
        };
        let suffix_clean = suffix.trim_start_matches('/');
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .map(|p| {
                if suffix_clean.is_empty() {
                    p
                } else {
                    p.join(suffix_clean)
                }
            })
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs
    } else {
        let candidate = root.join(trimmed);
        if candidate.is_dir() {
            vec![candidate]
        } else {
            Vec::new()
        }
    }
}

fn sanitize_id_fragment(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn detect_cargo_targets(root: &Path) -> Vec<RunCommandSpec> {
    let cargo_path = root.join("Cargo.toml");
    let Ok(raw) = std::fs::read_to_string(&cargo_path) else {
        return Vec::new();
    };
    let manifest = parse_cargo_manifest(&raw);
    let mut out = Vec::new();

    if manifest.has_workspace && !manifest.workspace_members.is_empty() {
        for member in &manifest.workspace_members {
            for member_dir in expand_workspace_member(root, member) {
                if out.len() >= MAX_CARGO_BINS {
                    return out;
                }
                let member_toml = member_dir.join("Cargo.toml");
                let Ok(member_raw) = std::fs::read_to_string(&member_toml) else {
                    continue;
                };
                let parsed = parse_cargo_manifest(&member_raw);
                let has_bin = parsed.has_bin_section || member_dir.join("src/main.rs").is_file();
                if !has_bin {
                    continue;
                }
                let Some(pkg_name) = parsed.package_name else {
                    continue;
                };
                out.push(RunCommandSpec {
                    id: format!("detected-cargo-{}", sanitize_id_fragment(&pkg_name)),
                    label: pkg_name.clone(),
                    command: format!("cargo run -p {pkg_name}"),
                    cwd_rel: None,
                    url: None,
                });
            }
        }
        return out;
    }

    let has_main = root.join("src/main.rs").is_file();
    if !manifest.has_bin_section && !has_main {
        return Vec::new();
    }
    let label = manifest
        .package_name
        .clone()
        .unwrap_or_else(|| "Cargo app".to_string());
    if !manifest.bin_names.is_empty() {
        for bin_name in manifest.bin_names.into_iter().take(MAX_CARGO_BINS) {
            let entry_label = if manifest.package_name.as_deref() == Some(bin_name.as_str()) {
                label.clone()
            } else {
                bin_name.clone()
            };
            out.push(RunCommandSpec {
                id: format!("detected-cargo-bin-{}", sanitize_id_fragment(&bin_name)),
                label: entry_label,
                command: format!("cargo run --bin {bin_name}"),
                cwd_rel: None,
                url: None,
            });
        }
    } else {
        out.push(RunCommandSpec {
            id: "detected-cargo".to_string(),
            label,
            command: "cargo run".to_string(),
            cwd_rel: None,
            url: None,
        });
    }
    out
}

fn detect_compose_targets(root: &Path) -> Vec<RunCommandSpec> {
    let candidates = [
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
    ];
    if candidates.iter().any(|name| root.join(name).is_file()) {
        vec![RunCommandSpec {
            id: "detected-docker-compose".to_string(),
            label: "Docker Compose".to_string(),
            command: "docker compose up".to_string(),
            cwd_rel: None,
            url: None,
        }]
    } else {
        Vec::new()
    }
}

fn extract_task_targets(content: &str, is_justfile: bool) -> Vec<String> {
    let allowed = ["dev", "run", "start", "serve"];
    let mut found = HashSet::new();
    for line in content.lines() {
        if line.is_empty() || line.starts_with(char::is_whitespace) || line.starts_with('#') {
            continue;
        }
        if is_justfile && (line.starts_with('@') || line.starts_with("alias ")) {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once(':') else {
            continue;
        };
        if !is_justfile && rhs.starts_with('=') {
            continue;
        }
        let target = if is_justfile {
            lhs.split_whitespace().next().unwrap_or("")
        } else {
            lhs.trim_end()
        };
        if allowed.contains(&target) {
            found.insert(target.to_string());
        }
    }
    allowed
        .iter()
        .filter(|name| found.contains(**name))
        .map(|name| (*name).to_string())
        .collect()
}

fn detect_make_and_just_targets(root: &Path) -> Vec<RunCommandSpec> {
    let mut out = Vec::new();
    let files = [
        ("Makefile", "make", "Make", false),
        ("justfile", "just", "Just", true),
    ];
    for (filename, tool, label_prefix, is_justfile) in files {
        if out.len() >= MAX_TASK_RUNNER_TARGETS {
            break;
        }
        let Ok(raw) = std::fs::read_to_string(root.join(filename)) else {
            continue;
        };
        for target in extract_task_targets(&raw, is_justfile) {
            if out.len() >= MAX_TASK_RUNNER_TARGETS {
                break;
            }
            out.push(RunCommandSpec {
                id: format!("detected-{tool}-{target}"),
                label: format!("{label_prefix} {target}"),
                command: format!("{tool} {target}"),
                cwd_rel: None,
                url: None,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-run-targets-{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_package_json_with_bun_pnpm_yarn_and_npm() {
        let cases = [
            (Some("bun.lock"), "bun run"),
            (Some("bun.lockb"), "bun run"),
            (Some("pnpm-lock.yaml"), "pnpm"),
            (Some("yarn.lock"), "yarn"),
            (None, "npm run"),
        ];
        for (lockfile, expected_runner) in cases {
            let dir = make_temp_dir("pkg");
            std::fs::write(
                dir.join("package.json"),
                r#"{"scripts":{"serve":"vite serve","preview":"vite preview","dev":"vite","build":"tsc"}}"#,
            )
            .unwrap();
            if let Some(lock) = lockfile {
                std::fs::write(dir.join(lock), "").unwrap();
            }
            let targets = detect_manifest_run_targets(&dir);
            assert_eq!(targets.len(), 2);
            assert_eq!(targets[0].id, "detected-pkg-dev");
            assert_eq!(targets[0].label, "Dev server");
            assert_eq!(targets[0].command, format!("{expected_runner} dev"));
            assert_eq!(targets[1].id, "detected-pkg-preview");
            assert_eq!(targets[1].label, "Preview");
            assert_eq!(targets[1].command, format!("{expected_runner} preview"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn detects_single_cargo_binary_and_named_bin() {
        let dir = make_temp_dir("cargo-single");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"demo-app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let targets = detect_manifest_run_targets(&dir);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].command, "cargo run");
        assert_eq!(targets[0].label, "demo-app");
        let _ = std::fs::remove_dir_all(&dir);

        let dir_named = make_temp_dir("cargo-named");
        std::fs::write(
            dir_named.join("Cargo.toml"),
            "[package]\nname = \"suite\"\n\n[[bin]]\nname = \"server\"\npath = \"src/server.rs\"\n",
        )
        .unwrap();
        let named_targets = detect_manifest_run_targets(&dir_named);
        assert_eq!(named_targets.len(), 1);
        assert_eq!(named_targets[0].command, "cargo run --bin server");
        assert_eq!(named_targets[0].label, "server");
        let _ = std::fs::remove_dir_all(&dir_named);
    }

    #[test]
    fn detects_cargo_workspace_binaries_capped_at_five() {
        let dir = make_temp_dir("cargo-ws");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\n  \"crates/*\",\n  \"api\",\n]\n",
        )
        .unwrap();
        for name in ["app1", "app2", "app3", "app4", "app5"] {
            let member = dir.join("crates").join(name);
            std::fs::create_dir_all(member.join("src")).unwrap();
            std::fs::write(member.join("src/main.rs"), "fn main() {}\n").unwrap();
            std::fs::write(
                member.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\n"),
            )
            .unwrap();
        }
        let lib_member = dir.join("crates/core-lib");
        std::fs::create_dir_all(lib_member.join("src")).unwrap();
        std::fs::write(lib_member.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            lib_member.join("Cargo.toml"),
            "[package]\nname = \"core-lib\"\n",
        )
        .unwrap();
        let api_member = dir.join("api");
        std::fs::create_dir_all(api_member.join("src")).unwrap();
        std::fs::write(api_member.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            api_member.join("Cargo.toml"),
            "[package]\nname = \"api\"\n",
        )
        .unwrap();

        let targets = detect_manifest_run_targets(&dir);
        assert_eq!(targets.len(), 5);
        assert!(targets.iter().all(|t| t.command.starts_with("cargo run -p ")));
        assert!(!targets.iter().any(|t| t.label == "core-lib"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_compose_makefile_justfile_go_and_django() {
        let dir = make_temp_dir("multi");
        std::fs::write(dir.join("docker-compose.yml"), "services: {}\n").unwrap();
        std::fs::write(dir.join("Makefile"), "build:\n\techo hi\ndev:\n\techo dev\nstart:\n\techo start\n").unwrap();
        std::fs::write(dir.join("go.mod"), "module example.com/demo\n").unwrap();
        std::fs::write(dir.join("main.go"), "package main\nfunc main() {}\n").unwrap();
        std::fs::write(dir.join("manage.py"), "print('django')\n").unwrap();

        let targets = detect_manifest_run_targets(&dir);
        let commands: Vec<&str> = targets.iter().map(|t| t.command.as_str()).collect();
        assert!(commands.contains(&"docker compose up"));
        assert!(commands.contains(&"make dev"));
        assert!(commands.contains(&"make start"));
        assert!(commands.contains(&"go run ."));
        assert!(commands.contains(&"python3 manage.py runserver"));
        let _ = std::fs::remove_dir_all(&dir);

        let just_dir = make_temp_dir("just");
        std::fs::write(just_dir.join("justfile"), "alias d := dev\nrun port='8080':\n    echo run\n").unwrap();
        let just_targets = detect_manifest_run_targets(&just_dir);
        assert_eq!(just_targets.len(), 1);
        assert_eq!(just_targets[0].command, "just run");
        let _ = std::fs::remove_dir_all(&just_dir);
    }

    #[test]
    fn resolves_priority_dedup_and_trust_flags() {
        let dir = make_temp_dir("resolve");
        std::fs::write(dir.join("bun.lock"), "").unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"scripts":{"dev":"vite","preview":"vite preview"}}"#,
        )
        .unwrap();

        let worker = vec![
            RunCommandSpec {
                id: "w-trusted".into(),
                label: "Worker Dev".into(),
                command: "bun run dev".into(),
                cwd_rel: None,
                url: Some("http://localhost:5173".into()),
            },
            RunCommandSpec {
                id: "w-untrusted".into(),
                label: "Custom Script".into(),
                command: "bash scripts/demo.sh".into(),
                cwd_rel: Some("apps/web".into()),
                url: None,
            },
        ];
        let project = vec![
            RunCommandSpec {
                id: "p-dev".into(),
                label: "Project Dev".into(),
                command: "bun run dev".into(),
                cwd_rel: None,
                url: None,
            },
            RunCommandSpec {
                id: "p-api".into(),
                label: "Project API".into(),
                command: "cargo run -p api".into(),
                cwd_rel: None,
                url: None,
            },
        ];

        let resolved = resolve_task_run_targets(&worker, &project, Some(&dir));
        assert_eq!(resolved.len(), 4);

        assert_eq!(resolved[0].id, "w-trusted");
        assert_eq!(resolved[0].source, RunTargetSource::Worker);
        assert!(resolved[0].trusted);

        assert_eq!(resolved[1].id, "w-untrusted");
        assert_eq!(resolved[1].source, RunTargetSource::Worker);
        assert!(!resolved[1].trusted);

        assert_eq!(resolved[2].id, "p-api");
        assert_eq!(resolved[2].source, RunTargetSource::Project);
        assert!(resolved[2].trusted);

        assert_eq!(resolved[3].id, "detected-pkg-preview");
        assert_eq!(resolved[3].source, RunTargetSource::Detected);
        assert!(!resolved[3].trusted);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_caps_at_ten_targets() {
        let workers: Vec<RunCommandSpec> = (0..12)
            .map(|i| RunCommandSpec {
                id: format!("w-{i}"),
                label: format!("Target {i}"),
                command: format!("echo {i}"),
                cwd_rel: None,
                url: None,
            })
            .collect();
        let resolved = resolve_task_run_targets(&workers, &[], None);
        assert_eq!(resolved.len(), 10);
    }
}
