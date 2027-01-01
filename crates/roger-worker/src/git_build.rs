use crate::self_update::{stamped_inputs, DEFAULT_ROGER_REPO_URL};
use roger_runtime::build_slots;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const BUILD_INPUTS_FILE: &str = "crates/roger-backend/build-inputs.txt";
const REMOTE_HEAD_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CLONE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const BUILD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
pub(crate) struct Toolchain {
    pub(crate) path: String,
    pub(crate) shims: Option<PathBuf>,
    pub(crate) target_dir: Option<PathBuf>,
}

impl Toolchain {
    pub(crate) fn system() -> Self {
        Self {
            path: augmented_path_env(),
            shims: build_slots::shim_dir().map(Path::to_path_buf),
            target_dir: std::env::var_os("CARGO_TARGET_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn with_path(path: String) -> Self {
        Self {
            path,
            shims: None,
            target_dir: None,
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.env("PATH", &self.path).env("GIT_TERMINAL_PROMPT", "0");
        command
    }

    pub(crate) async fn git(&self, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
        self.git_within(args, cwd, GIT_TIMEOUT).await
    }

    async fn git_within(
        &self,
        args: &[&str],
        cwd: Option<&Path>,
        limit: Duration,
    ) -> Result<String, String> {
        let mut command = self.command("git");
        command.args(args);
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        run(command, &format!("git {}", args.join(" ")), limit).await
    }

    pub(crate) async fn clone_repo(
        &self,
        url: &str,
        branch: &str,
        dest: &Path,
    ) -> Result<(), String> {
        validate_repo_url(url)?;
        validate_branch(branch)?;
        let parent = dest
            .parent()
            .ok_or_else(|| format!("{} has no parent folder", dest.display()))?;
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        let partial = dest.with_extension("cloning");
        remove_dir_if_present(&partial)?;
        let partial_arg = partial.to_string_lossy().into_owned();
        let cloned = self
            .git_within(
                &["clone", "--branch", branch, "--single-branch", "--", url, &partial_arg],
                None,
                CLONE_TIMEOUT,
            )
            .await;
        if let Err(e) = cloned {
            remove_dir_if_present(&partial)?;
            return Err(e);
        }
        remove_dir_if_present(dest)?;
        fs::rename(&partial, dest).map_err(|e| format!("{}: {e}", dest.display()))
    }

    pub(crate) async fn fetch(&self, dir: &Path, branch: &str) -> Result<(), String> {
        validate_branch(branch)?;
        let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        self.git(&["fetch", "origin", &refspec], Some(dir)).await.map(drop)
    }

    pub(crate) async fn last_input_commit(
        &self,
        dir: &Path,
        branch: &str,
    ) -> Result<String, String> {
        let remote_ref = format!("origin/{branch}");
        // why: the new build stamps itself from the list at its own commit, not the running one.
        let listed = self
            .git(&["show", &format!("{remote_ref}:{BUILD_INPUTS_FILE}")], Some(dir))
            .await
            .unwrap_or_else(|_| stamped_inputs().to_string());
        let mut args = vec!["log", "-1", "--format=%H", remote_ref.as_str(), "--"];
        args.extend(listed.lines().map(str::trim).filter(|l| !l.is_empty()));
        let commit = self.git(&args, Some(dir)).await?;
        if commit.is_empty() {
            return Err(format!(
                "origin/{branch} has no commit touching the backend's build inputs."
            ));
        }
        Ok(commit)
    }

    pub(crate) async fn pinned_commit(
        &self,
        dir: &Path,
        branch: &str,
        commit: &str,
    ) -> Result<String, String> {
        let commit = validate_commit(commit)?;
        let object = format!("{commit}^{{commit}}");
        let full = self
            .git(&["rev-parse", "--verify", "--quiet", &object], Some(dir))
            .await
            .ok()
            .filter(|full| full.starts_with(&commit))
            .ok_or_else(|| format!("Commit {commit} is not in the Roger repository."))?;
        let remote_ref = format!("origin/{branch}");
        self.git(&["merge-base", "--is-ancestor", &full, &remote_ref], Some(dir))
            .await
            .map_err(|_| format!("Commit {commit} is not part of {remote_ref}."))?;
        Ok(full)
    }

    /// why: when `exe` is cargo's own output, building would replace the running build before it
    /// can be saved, so the new one is moved aside and the old one put back.
    pub(crate) async fn cargo_build(
        &self,
        source_dir: &Path,
        exe: Option<&Path>,
    ) -> Result<PathBuf, String> {
        let target_dir = source_dir.join(
            self.target_dir
                .as_deref()
                .unwrap_or_else(|| Path::new("target")),
        );
        let built = target_dir.join("release").join("roger-backend");
        let kept = match exe.filter(|exe| same_file(exe, &built)) {
            Some(_) => Some(KeptInPlace::save(&built)?),
            None => None,
        };

        // why: a corrupt incremental cache must not fail an update, so a failed build is retried once without it.
        if self.run_cargo(source_dir, &target_dir, true).await.is_err() {
            self.run_cargo(source_dir, &target_dir, false).await?;
        }

        if !built.is_file() {
            return Err(format!("The build left no binary at {}", built.display()));
        }
        if kept.is_none() {
            return Ok(built);
        }
        let aside = built.with_extension("built");
        fs::rename(&built, &aside).map_err(|e| format!("{}: {e}", aside.display()))?;
        Ok(aside)
    }

    async fn run_cargo(
        &self,
        source_dir: &Path,
        target_dir: &Path,
        incremental: bool,
    ) -> Result<(), String> {
        let incremental = format!("profile.release.incremental={incremental}");
        let mut args = vec![
            "build",
            "--release",
            // why: the shipped profile compiles on one core, which nearly exhausts the hub's update timeout on a Raspberry Pi.
            "--config",
            "profile.release.codegen-units=16",
            "--config",
            "profile.release.lto=\"off\"",
            "--config",
            &incremental,
            "-p",
            "roger-backend",
            "--bin",
            "roger-backend",
            "--no-default-features",
            "--features",
            "hub",
        ];
        let program = if on_path("nice", &self.path) {
            args.splice(0..0, ["-n", "10", "cargo"]);
            "nice"
        } else {
            "cargo"
        };
        let mut command = self.command(program);
        command
            .args(&args)
            .current_dir(source_dir)
            .env("CARGO_TARGET_DIR", target_dir);
        if let Some(shims) = &self.shims {
            build_slots::forget_inherited_slot(&mut command);
            command.env(
                "PATH",
                build_slots::path_with_shims(shims, Some(self.path.clone().into())),
            );
        }
        run(command, &format!("{program} {}", args.join(" ")), BUILD_TIMEOUT)
            .await
            .map(drop)
    }
}

struct KeptInPlace {
    exe: PathBuf,
    saved: PathBuf,
}

impl KeptInPlace {
    fn save(exe: &Path) -> Result<Self, String> {
        let saved = exe.with_extension("running");
        fs::copy(exe, &saved).map_err(|e| format!("{}: {e}", saved.display()))?;
        Ok(Self {
            exe: exe.to_path_buf(),
            saved,
        })
    }
}

impl Drop for KeptInPlace {
    fn drop(&mut self) {
        if let Err(e) = fs::rename(&self.saved, &self.exe) {
            eprintln!(
                "[update] cannot put {} back at {}: {e}",
                self.saved.display(),
                self.exe.display()
            );
        }
    }
}

struct KillGroup(Option<libc::pid_t>);

impl Drop for KillGroup {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            // SAFETY: killpg takes no pointers, and the group is the one this command leads.
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
        }
    }
}

async fn run(mut command: Command, label: &str, limit: Duration) -> Result<String, String> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to run `{label}`: {e}"))?;
    // why: a timeout or an abandoned request must also stop the compilers and helpers underneath.
    let mut group = KillGroup(child.id().and_then(|id| libc::pid_t::try_from(id).ok()));
    let output = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| format!("`{label}` did not finish within {}s", limit.as_secs()))?
        .map_err(|e| format!("Failed to run `{label}`: {e}"))?;
    group.0 = None;
    if !output.status.success() {
        let summary = summarize_output(&output.stdout, &output.stderr);
        return Err(format!("`{label}` failed ({}): {summary}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn summarize_output(stdout: &[u8], stderr: &[u8]) -> String {
    let err_text = String::from_utf8_lossy(stderr);
    let out_text = String::from_utf8_lossy(stdout);
    let source = if !err_text.trim().is_empty() {
        err_text
    } else {
        out_text
    };
    let lines: Vec<&str> = source
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(12);
    lines[start..].join("\n")
}

fn augmented_path_env() -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        let cargo_bin = home.join(".cargo").join("bin");
        if cargo_bin.is_dir() {
            parts.push(cargo_bin.to_string_lossy().to_string());
        }
    }
    if let Ok(existing) = std::env::var("PATH") {
        if !existing.trim().is_empty() {
            parts.push(existing);
        }
    }
    parts.join(":")
}

fn on_path(program: &str, path: &str) -> bool {
    std::env::split_paths(path).any(|dir| dir.join(program).is_file())
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn remove_dir_if_present(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("remove {}: {e}", dir.display())),
    }
}

pub(crate) fn validate_commit(raw: &str) -> Result<String, String> {
    let commit = raw.trim();
    if !(7..=40).contains(&commit.len()) || !commit.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("'{commit}' is not a commit id."));
    }
    Ok(commit.to_ascii_lowercase())
}

fn validate_branch(branch: &str) -> Result<(), String> {
    let unsafe_char = |c: char| c.is_whitespace() || c.is_control() || ":^~?*[\\".contains(c);
    if branch.is_empty()
        || branch.starts_with('-')
        || branch.contains("..")
        || branch.chars().any(unsafe_char)
    {
        return Err(format!("'{branch}' is not a branch name."));
    }
    Ok(())
}

fn validate_repo_url(url: &str) -> Result<(), String> {
    if url.is_empty() || url.starts_with('-') {
        return Err(format!("'{url}' is not a repository address."));
    }
    Ok(())
}

pub(crate) fn short_commit(full: &str) -> String {
    full.chars().take(12).collect()
}

pub fn missing_build_tools() -> Vec<&'static str> {
    let path = augmented_path_env();
    ["git", "cargo"]
        .into_iter()
        .filter(|tool| {
            !std::process::Command::new(tool)
                .arg("--version")
                .env("PATH", &path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
        .collect()
}

pub async fn remote_head(repo_url: &str, branch: &str) -> Result<String, String> {
    let (repo_url, branch) = (repo_url.trim(), branch.trim());
    validate_repo_url(repo_url)?;
    validate_branch(branch)?;
    let wanted = format!("refs/heads/{branch}");
    let listed = Toolchain::system()
        .git_within(
            &["ls-remote", "--", repo_url, &wanted],
            None,
            REMOTE_HEAD_TIMEOUT,
        )
        .await?;
    listed
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, name)| *name == wanted)
        .map(|(sha, _)| sha.to_string())
        .ok_or_else(|| format!("{repo_url} has no branch '{branch}'."))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetCommit {
    pub commit: String,
    pub head: String,
}

pub struct ManagedSource {
    dir: PathBuf,
    repo_url: String,
    branch: String,
    tools: Option<Toolchain>,
    lock: tokio::sync::Mutex<()>,
}

impl ManagedSource {
    pub fn new(data_dir: &Path, repo_url: &str, branch: &str) -> Self {
        let data_dir = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        let or_default = |value: &str, default: &str| {
            let value = value.trim();
            if value.is_empty() { default } else { value }.to_string()
        };
        Self {
            dir: data_dir.join("roger-src"),
            repo_url: or_default(repo_url, DEFAULT_ROGER_REPO_URL),
            branch: or_default(branch, "main"),
            tools: None,
            lock: tokio::sync::Mutex::new(()),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_tool_path(mut self, path: impl Into<String>) -> Self {
        self.tools = Some(Toolchain::with_path(path.into()));
        self
    }

    fn tools(&self) -> Toolchain {
        let mut tools = self.tools.clone().unwrap_or_else(Toolchain::system);
        // why: an inherited CARGO_TARGET_DIR may be someone's own checkout.
        tools.target_dir = None;
        tools
    }

    async fn prepare(&self, tools: &Toolchain) -> Result<(), String> {
        validate_repo_url(&self.repo_url)?;
        validate_branch(&self.branch)?;
        if !self.dir.join(".git").is_dir() {
            return tools
                .clone_repo(&self.repo_url, &self.branch, &self.dir)
                .await;
        }
        let origin = tools
            .git(&["config", "--get", "remote.origin.url"], Some(&self.dir))
            .await?;
        if origin != self.repo_url {
            tools
                .git(
                    &["remote", "set-url", "origin", &self.repo_url],
                    Some(&self.dir),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn target_commit(&self) -> Result<TargetCommit, String> {
        let _guard = self.lock.lock().await;
        let tools = self.tools();
        self.prepare(&tools).await?;
        tools.fetch(&self.dir, &self.branch).await?;
        let remote_ref = format!("origin/{}", self.branch);
        let head = tools
            .git(&["rev-parse", &remote_ref], Some(&self.dir))
            .await?;
        let commit = tools.last_input_commit(&self.dir, &self.branch).await?;
        Ok(TargetCommit {
            commit: short_commit(&commit),
            head,
        })
    }

    pub async fn has_commit(&self, commit: &str) -> bool {
        let _guard = self.lock.lock().await;
        self.tools()
            .pinned_commit(&self.dir, &self.branch, commit)
            .await
            .is_ok()
    }

    pub async fn build(&self, commit: &str) -> Result<PathBuf, String> {
        let commit = validate_commit(commit)?;
        let _guard = self.lock.lock().await;
        let tools = self.tools();
        self.prepare(&tools).await?;
        let full = match tools.pinned_commit(&self.dir, &self.branch, &commit).await {
            Ok(full) => full,
            Err(_) => {
                tools.fetch(&self.dir, &self.branch).await?;
                tools.pinned_commit(&self.dir, &self.branch, &commit).await?
            }
        };
        // why: a git that was killed leaves its lock behind, and nothing else uses this clone.
        let _ = fs::remove_file(self.dir.join(".git").join("index.lock"));
        tools
            .git(&["checkout", "--force", "--detach", &full], Some(&self.dir))
            .await?;
        let exe = std::env::current_exe().ok();
        tools.cargo_build(&self.dir, exe.as_deref()).await
    }
}
