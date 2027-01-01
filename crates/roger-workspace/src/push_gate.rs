use crate::affected_tests::{parse_rules, GateRules, MERGE_GATE_PATH};
use crate::cargo_seed;
use crate::gate_receipts::{
    self, name_commits, ReceiptSource, ReceiptState, TestedMerge, PROTECTED_BRANCH,
};
use crate::git_diff::{
    add_detached_worktree, read_file_at, resolve_commit, run_git, run_git_with_timeout,
    worktree_has_uncommitted_files,
};
use crate::test_plan::{
    failed_tests, is_waiting_for_slot, junit_config, nextest_filtered_command, parse_crates,
    prepare_steps, METADATA_COMMAND, NEXTEST_BUILD_FAILED, NEXTEST_TESTS_FAILED,
    NEXTEST_VERSION_COMMAND,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::signal::unix::{signal, Signal, SignalKind};
use uuid::Uuid;

const TICK: Duration = Duration::from_millis(200);
const PIPE_GRACE: Duration = Duration::from_secs(2);
// why: nextest gives its tests ten seconds to stop before it kills them.
const STOP_GRACE: Duration = Duration::from_secs(13);
const MAX_TAIL_CHARS: usize = 4096;
const MAX_NAMED_TESTS: usize = 20;
const INSTALL_NEXTEST: &str = "cargo install cargo-nextest --locked";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub local_sha: String,
    pub remote_sha: Option<String>,
}

fn is_zero(sha: &str) -> bool {
    sha.bytes().all(|b| b == b'0')
}

pub fn protected_updates(refs: &str) -> Result<Vec<Update>, String> {
    let protected = format!("refs/heads/{PROTECTED_BRANCH}");
    let mut updates = Vec::new();
    for line in refs.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [_, local_sha, remote_ref, remote_sha] = fields[..] else {
            return Err(format!("git sent a line this check does not know: {line}"));
        };
        if remote_ref == protected && !is_zero(local_sha) {
            updates.push(Update {
                local_sha: local_sha.to_string(),
                remote_sha: (!is_zero(remote_sha)).then(|| remote_sha.to_string()),
            });
        }
    }
    Ok(updates)
}

struct Interrupts {
    int: Signal,
    term: Signal,
    hup: Signal,
}

impl Interrupts {
    fn listen() -> Result<Self, String> {
        let on = |kind| signal(kind).map_err(|e| format!("could not listen for signals: {e}"));
        Ok(Self {
            int: on(SignalKind::interrupt())?,
            term: on(SignalKind::terminate())?,
            hup: on(SignalKind::hangup())?,
        })
    }

    async fn next(&mut self) {
        tokio::select! {
            _ = self.int.recv() => {}
            _ = self.term.recv() => {}
            _ = self.hup.recv() => {}
        }
    }
}

struct Checkout {
    repo: PathBuf,
    dir: PathBuf,
    is_temporary: bool,
}

impl Checkout {
    async fn open(repo: &Path, sha: &str) -> Result<Self, String> {
        let is_checked_out = resolve_commit(repo, "HEAD").await.is_ok_and(|head| head == sha)
            && !worktree_has_uncommitted_files(repo).await?;
        if is_checked_out {
            return Ok(Self {
                repo: repo.to_path_buf(),
                dir: repo.to_path_buf(),
                is_temporary: false,
            });
        }
        let dir = std::env::temp_dir().join(format!("roger-push-gate-{}", Uuid::new_v4()));
        add_detached_worktree(repo, &dir, sha).await?;
        Ok(Self {
            repo: repo.to_path_buf(),
            dir,
            is_temporary: true,
        })
    }

    async fn close(self) {
        if !self.is_temporary {
            return;
        }
        let dir = self.dir.to_string_lossy().to_string();
        let args = ["worktree", "remove", "--force", &dir];
        if let Err(e) = run_git_with_timeout(&self.repo, &args, 60).await {
            eprintln!("[roger-gate] could not remove {dir}: {e}");
        }
    }
}

struct Tests<'a> {
    dir: &'a Path,
    limit: Duration,
    left: Duration,
    interrupts: Interrupts,
}

fn echo<R: AsyncRead + Unpin + Send + 'static>(
    mut pipe: R,
    tail: Arc<Mutex<String>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut bytes = [0u8; 8192];
        while let Ok(count @ 1..) = pipe.read(&mut bytes).await {
            let _ = std::io::stderr().write_all(&bytes[..count]);
            if let Ok(mut tail) = tail.lock() {
                tail.push_str(&String::from_utf8_lossy(&bytes[..count]));
                if let Some((cut, _)) = tail.char_indices().rev().nth(MAX_TAIL_CHARS) {
                    tail.drain(..cut);
                }
            }
        }
    })
}

fn signal_group(child: &Child, signal: libc::c_int) {
    if let Some(pid) = child.id() {
        // SAFETY: the child leads its own process group and has not been waited for yet.
        unsafe {
            libc::killpg(pid as libc::pid_t, signal);
        }
    }
}

async fn stop(child: &mut Child) {
    signal_group(child, libc::SIGTERM);
    if tokio::time::timeout(STOP_GRACE, child.wait()).await.is_err() {
        signal_group(child, libc::SIGKILL);
        let _ = child.wait().await;
    }
}

impl Tests<'_> {
    async fn run(&mut self, script: &str) -> Result<ExitStatus, String> {
        // why: an inherited target dir skips the seeded checkout target and collides across runs.
        let mut child = Command::new("sh")
            .args(["-c", script])
            .current_dir(self.dir)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_TARGET_DIR")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start a shell: {e}"))?;
        let tail = Arc::new(Mutex::new(String::new()));
        let pipes = [
            child.stdout.take().map(|pipe| echo(pipe, tail.clone())),
            child.stderr.take().map(|pipe| echo(pipe, tail.clone())),
        ];
        let status = loop {
            let started = Instant::now();
            tokio::select! {
                status = child.wait() => {
                    break status.map_err(|e| format!("could not wait for `{script}`: {e}"))?;
                }
                () = self.interrupts.next() => {
                    stop(&mut child).await;
                    return Err("the tests were interrupted".to_string());
                }
                () = tokio::time::sleep(TICK) => {}
            }
            if tail.lock().is_ok_and(|tail| is_waiting_for_slot(&tail)) {
                continue;
            }
            self.left = self.left.saturating_sub(started.elapsed());
            if self.left.is_zero() {
                stop(&mut child).await;
                return Err(format!(
                    "the tests did not finish within {}",
                    in_words(self.limit)
                ));
            }
        };
        for pipe in pipes.into_iter().flatten() {
            let _ = tokio::time::timeout(PIPE_GRACE, pipe).await;
        }
        Ok(status)
    }

    async fn run_all(&mut self, rules: &GateRules, crates: &[String]) -> Result<(), String> {
        if !self.run(NEXTEST_VERSION_COMMAND).await?.success() {
            return Err(format!(
                "cargo nextest did not run. Install it with `{INSTALL_NEXTEST}`"
            ));
        }
        for step in prepare_steps(rules, crates) {
            let status = self.run(step).await?;
            if !status.success() {
                return Err(format!("`{step}` failed ({status})"));
            }
        }
        let scratch = std::env::temp_dir().join(format!("roger-push-gate-report-{}", Uuid::new_v4()));
        let report = scratch.join("report.xml");
        let config = scratch.join("nextest.toml");
        std::fs::create_dir_all(&scratch)
            .and_then(|()| std::fs::write(&config, junit_config(&report.to_string_lossy())))
            .map_err(|e| format!("could not write to {}: {e}", scratch.display()))?;
        let script = nextest_filtered_command(crates, &[], &config);
        let status = self.run(&script).await;
        let failed = std::fs::read_to_string(&report)
            .map(|xml| failed_tests(&xml))
            .unwrap_or_default();
        let _ = std::fs::remove_dir_all(&scratch);
        let status = status?;
        match status.code() {
            Some(0) => Ok(()),
            Some(NEXTEST_TESTS_FAILED) => Err(describe_failures(&failed)),
            Some(NEXTEST_BUILD_FAILED) => Err("the tests did not build".to_string()),
            _ => Err(format!("cargo nextest stopped early ({status})")),
        }
    }
}

fn in_words(limit: Duration) -> String {
    match limit.as_secs() {
        secs if secs >= 60 => format!("{} minutes", secs / 60),
        secs => format!("{secs} seconds"),
    }
}

fn describe_failures(failed: &[String]) -> String {
    let mut lines = vec![format!("{} affected tests failed:", failed.len())];
    lines.extend(
        failed
            .iter()
            .take(MAX_NAMED_TESTS)
            .map(|name| format!("  {name}")),
    );
    if failed.len() > MAX_NAMED_TESTS {
        lines.push(format!("  and {} more", failed.len() - MAX_NAMED_TESTS));
    }
    lines.join("\n")
}

async fn changed_files(repo: &Path, update: &Update) -> Result<Option<Vec<String>>, String> {
    let Some(remote) = &update.remote_sha else {
        return Ok(None);
    };
    if resolve_commit(repo, remote).await.is_err() {
        return Err(format!(
            "the remote {PROTECTED_BRANCH} is not in this clone. Run `git fetch` first"
        ));
    }
    let untested = gate_receipts::untested_since(repo, remote, &update.local_sha).await?;
    if !untested.commits.is_empty() {
        eprintln!("[roger-gate] Not tested yet: {}", name_commits(&untested.commits));
    }
    Ok(Some(untested.files))
}

async fn select_crates(
    dir: &Path,
    files: Option<&[String]>,
    rules: &GateRules,
    old_root_toml: Option<&str>,
    new_root_toml: Option<&str>,
) -> Result<Vec<String>, String> {
    let out = Command::new("sh")
        .args(["-c", METADATA_COMMAND])
        .current_dir(dir)
        .output()
        .await
        .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let graph = parse_crates(&String::from_utf8_lossy(&out.stdout))?;
    match files {
        Some(files) => graph.affected_with_root_manifest(files, rules, old_root_toml, new_root_toml),
        None => Ok(graph.all()),
    }
}

async fn test_checkout(
    checkout: &Checkout,
    files: Option<&[String]>,
    rules: &GateRules,
    limit: Duration,
    old_root_toml: Option<&str>,
    new_root_toml: Option<&str>,
) -> Result<Vec<String>, String> {
    let crates = select_crates(&checkout.dir, files, rules, old_root_toml, new_root_toml).await?;
    if crates.is_empty() {
        eprintln!("[roger-gate] No tests are affected.");
        return Ok(crates);
    }
    eprintln!(
        "[roger-gate] Testing {} crates before the push: {}",
        crates.len(),
        crates.join(", ")
    );
    if checkout.is_temporary {
        cargo_seed::seed(&checkout.repo, &checkout.dir).await;
    }
    let mut tests = Tests {
        dir: &checkout.dir,
        limit,
        left: limit,
        interrupts: Interrupts::listen()?,
    };
    let started = Instant::now();
    tests.run_all(rules, &crates).await.map_err(|reason| {
        format!(
            "{reason}\nTested for {}s: {}",
            started.elapsed().as_secs(),
            crates.join(", ")
        )
    })?;
    Ok(crates)
}

pub async fn check(repo: &Path, update: &Update, limit: Option<Duration>) -> Result<(), String> {
    let rules_at = update.remote_sha.as_ref().unwrap_or(&update.local_sha);
    let files = changed_files(repo, update).await?;
    if files.as_ref().is_some_and(Vec::is_empty) {
        return Ok(());
    }
    let Some(rules) = read_file_at(repo, rules_at, MERGE_GATE_PATH).await? else {
        return Ok(());
    };
    let rules = parse_rules(&rules)?;
    let limit = limit.unwrap_or(Duration::from_secs(rules.timeout_minutes * 60));
    let (old_root_toml, new_root_toml) =
        if files.as_ref().is_some_and(|list| list.iter().any(|f| f == "Cargo.toml")) {
            let old = match &update.remote_sha {
                Some(remote) => read_file_at(repo, remote, "Cargo.toml").await?,
                None => None,
            };
            let new = read_file_at(repo, &update.local_sha, "Cargo.toml").await?;
            (old, new)
        } else {
            (None, None)
        };
    let checkout = Checkout::open(repo, &update.local_sha).await?;
    let outcome = test_checkout(
        &checkout,
        files.as_deref(),
        &rules,
        limit,
        old_root_toml.as_deref(),
        new_root_toml.as_deref(),
    )
    .await;
    checkout.close().await;
    let crates = outcome?;
    if let Some(remote) = &update.remote_sha {
        let tested = TestedMerge {
            state: ReceiptState::Passed,
            crates,
        };
        gate_receipts::record(repo, remote, &update.local_sha, tested, ReceiptSource::Hook).await?;
    }
    Ok(())
}

pub async fn pre_push(dir: &Path, refs: &str) -> Result<(), String> {
    let repo = run_git(dir, &["rev-parse", "--show-toplevel"]).await?;
    let repo = Path::new(repo.trim());
    for update in protected_updates(refs)? {
        check(repo, &update, None).await?;
    }
    Ok(())
}
