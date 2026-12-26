use super::env::augmented_path;
use anyhow::{bail, Context, Result};
use roger_core::{DevBackendState, DevBackendStatus};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const BACKEND_CRATE: &str = "crates/roger-backend";
const MAX_LISTED_FILES: usize = 8;
const MAX_ERROR_CHARS: usize = 240;

pub type SourceTimes = BTreeMap<PathBuf, SystemTime>;

pub fn source_times(root: &Path) -> SourceTimes {
    let backend = root.join(BACKEND_CRATE);
    let mut times = SourceTimes::new();
    let mut pending = vec![
        root.join("Cargo.toml"),
        root.join("Cargo.lock"),
        backend.join("Cargo.toml"),
        backend.join("src"),
    ];
    while let Some(path) = pending.pop() {
        // why: an editor can replace a file between listing and reading it; the next pass sees it.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                pending.extend(entries.flatten().map(|entry| entry.path()));
            }
        } else if is_source_file(&path) {
            if let Ok(modified) = meta.modified() {
                times.insert(path, modified);
            }
        }
    }
    times
}

fn is_source_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "rs")
        || path.ends_with("Cargo.toml")
        || path.ends_with("Cargo.lock")
}

pub fn changed_names(before: &SourceTimes, after: &SourceTimes) -> Vec<String> {
    let edited = after
        .iter()
        .filter(|(path, time)| before.get(*path) != Some(*time))
        .map(|(path, _)| path);
    let removed = before.keys().filter(|path| !after.contains_key(*path));
    edited
        .chain(removed)
        .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .collect()
}

#[derive(Debug)]
pub struct DevProgress {
    status: DevBackendStatus,
    changed: Vec<String>,
    changed_during_build: bool,
}

impl DevProgress {
    pub fn new() -> Self {
        Self {
            status: DevBackendStatus {
                enabled: true,
                ..Default::default()
            },
            changed: Vec::new(),
            changed_during_build: false,
        }
    }

    pub fn status(&self) -> DevBackendStatus {
        self.status.clone()
    }

    pub fn is_building(&self) -> bool {
        self.status.state == DevBackendState::Building
    }

    pub fn files_changed(&mut self, names: Vec<String>) {
        for name in names {
            if !self.changed.contains(&name) {
                self.changed.push(name);
            }
        }
        if self.is_building() {
            self.changed_during_build = true;
        } else {
            self.mark_stale();
        }
    }

    pub fn building(&mut self) {
        self.changed_during_build = false;
        self.status.state = DevBackendState::Building;
        self.status.error = None;
    }

    pub fn reloading(&mut self) {
        self.status.state = DevBackendState::Reloading;
    }

    pub fn failed(&mut self, error: String) {
        self.status.state = DevBackendState::Error;
        self.status.error = Some(error);
    }

    pub fn reloaded(&mut self) {
        self.status.last_reloaded_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        if self.changed_during_build {
            self.mark_stale();
        } else {
            self.changed.clear();
            self.status.changed_files.clear();
            self.status.state = DevBackendState::Clean;
            self.status.error = None;
        }
    }

    fn mark_stale(&mut self) {
        self.status.state = DevBackendState::Stale;
        self.status.error = None;
        self.status.changed_files = self.changed.iter().take(MAX_LISTED_FILES).cloned().collect();
    }
}

pub async fn build_backend(root: &Path, home: &Path) -> Result<()> {
    let mut child = Command::new("cargo")
        .args(["build", "-p", "roger-backend"])
        .current_dir(root)
        .env("PATH", augmented_path(home, std::env::var_os("PATH")))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("failed to run cargo")?;
    let stderr = child.stderr.take().context("cargo has no stderr")?;
    let mut lines = BufReader::new(stderr).lines();
    let mut output = Vec::new();
    while let Some(line) = lines.next_line().await.context("failed to read cargo output")? {
        eprintln!("[dev-build] {line}");
        output.push(line);
    }
    let status = child.wait().await.context("failed to wait for cargo")?;
    if !status.success() {
        bail!(cargo_error_summary(&output));
    }
    Ok(())
}

fn cargo_error_summary(lines: &[String]) -> String {
    let mut lines = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let first_error = lines
        .clone()
        .find(|l| l.starts_with("error:") || l.starts_with("error["));
    first_error
        .or_else(|| lines.next_back())
        .unwrap_or("cargo build failed")
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_edited_added_and_removed_backend_sources_only() {
        let root = std::env::temp_dir().join(format!("roger_app_watch_{}", std::process::id()));
        let src = root.join(BACKEND_CRATE).join("src");
        std::fs::create_dir_all(src.join("http")).unwrap();
        std::fs::write(root.join("Cargo.lock"), "").unwrap();
        std::fs::write(src.join("main.rs"), "").unwrap();
        std::fs::write(src.join("gone.rs"), "").unwrap();
        let before = source_times(&root);
        assert_eq!(before.len(), 3);
        assert!(changed_names(&before, &source_times(&root)).is_empty());

        std::fs::write(src.join("http/new.rs"), "").unwrap();
        std::fs::write(src.join("notes.md"), "").unwrap();
        std::fs::remove_file(src.join("gone.rs")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(src.join("main.rs"))
            .unwrap()
            .set_modified(UNIX_EPOCH)
            .unwrap();
        let mut names = changed_names(&before, &source_times(&root));
        std::fs::remove_dir_all(&root).unwrap();
        names.sort();
        assert_eq!(names, ["gone.rs", "main.rs", "new.rs"]);
    }

    #[test]
    fn edits_during_a_build_leave_the_new_backend_stale() {
        let mut dev = DevProgress::new();
        dev.files_changed(vec!["a.rs".into(), "a.rs".into()]);
        assert_eq!(dev.status().state, DevBackendState::Stale);
        assert_eq!(dev.status().changed_files, ["a.rs"]);

        dev.building();
        dev.files_changed(vec!["b.rs".into()]);
        assert_eq!(dev.status().state, DevBackendState::Building);
        dev.reloading();
        dev.reloaded();
        assert_eq!(dev.status().state, DevBackendState::Stale);
        assert_eq!(dev.status().changed_files, ["a.rs", "b.rs"]);

        dev.building();
        dev.reloaded();
        assert_eq!(dev.status().state, DevBackendState::Clean);
        assert!(dev.status().changed_files.is_empty());
    }

    #[test]
    fn summarises_the_first_compiler_error() {
        let lines = |raw: &str| raw.lines().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(
            cargo_error_summary(&lines(
                "warning: unused\nerror[E0425]: cannot find value `x`\nerror: could not compile"
            )),
            "error[E0425]: cannot find value `x`"
        );
        assert_eq!(cargo_error_summary(&lines("linker died\n\n")), "linker died");
        assert_eq!(cargo_error_summary(&[]), "cargo build failed");
    }
}
