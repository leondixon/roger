use crate::affected_tests::{parse_rules, MERGE_GATE_PATH};
use crate::git_diff::{is_ancestor, read_file_at, resolve_commit, run_git};
use crate::test_plan::{parse_crates, METADATA_COMMAND};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROTECTED_BRANCH: &str = "main";
pub const HOOKS_PATH: &str = ".githooks";

const RECEIPTS_DIR: &str = "roger/gate";
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const METADATA_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_NAMED_COMMITS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptState {
    Passed,
    Overridden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptSource {
    App,
    Hook,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub from: String,
    pub to: String,
    pub state: ReceiptState,
    pub crates: Vec<String>,
    pub source: ReceiptSource,
    pub finished_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestedMerge {
    pub state: ReceiptState,
    pub crates: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Untested {
    pub commits: Vec<String>,
    pub files: Vec<String>,
}

async fn receipts_dir(repo: &Path) -> Result<PathBuf, String> {
    let common = run_git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    Ok(PathBuf::from(common.trim()).join(RECEIPTS_DIR))
}

pub async fn record(
    repo: &Path,
    from: &str,
    to: &str,
    tested: TestedMerge,
    source: ReceiptSource,
) -> Result<(), String> {
    let dir = receipts_dir(repo).await?;
    let receipt = Receipt {
        from: from.to_string(),
        to: to.to_string(),
        state: tested.state,
        crates: tested.crates,
        source,
        finished_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    let json = serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{to}.json"));
    let temp = dir.join(format!("{to}.{}.tmp", std::process::id()));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&temp, json))
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    remove_old(&dir);
    Ok(())
}

fn remove_old(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let is_old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > MAX_AGE));
        if is_old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn read(dir: &Path, to: &str) -> Option<Receipt> {
    let text = std::fs::read_to_string(dir.join(format!("{to}.json"))).ok()?;
    match serde_json::from_str::<Receipt>(&text) {
        Ok(receipt) => (receipt.to == to).then_some(receipt),
        Err(e) => {
            eprintln!("[gate] ignoring the unreadable receipt of {to}: {e}");
            None
        }
    }
}

pub async fn untested_since(repo: &Path, remote: &str, tip: &str) -> Result<Untested, String> {
    let dir = receipts_dir(repo).await?;
    let range = format!("{remote}..{tip}");
    let line: Vec<String> = run_git(repo, &["rev-list", "--first-parent", &range])
        .await?
        .lines()
        .map(str::to_string)
        .collect();
    let mut untested = Untested::default();
    let mut files = BTreeSet::new();
    let mut at = 0;
    while let Some(commit) = line.get(at) {
        if let Some(receipt) = read(&dir, commit) {
            if let Some(from) = line.iter().skip(at + 1).position(|sha| *sha == receipt.from) {
                at += from + 1;
                continue;
            }
            if is_ancestor(repo, &receipt.from, remote).await {
                break;
            }
        }
        let parent = resolve_commit(repo, &format!("{commit}^1"))
            .await
            .map_err(|_| format!("{commit} has no parent to compare it with"))?;
        let changed = run_git(
            repo,
            &["diff", "--name-only", "--no-renames", "-z", &parent, commit],
        )
        .await?;
        files.extend(
            changed
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_string),
        );
        let named = run_git(repo, &["show", "-s", "--format=%h %s", commit]).await?;
        untested.commits.push(named.trim().to_string());
        at += 1;
    }
    untested.files = files.into_iter().collect();
    Ok(untested)
}

async fn needs_tests(repo: &Path, rules: &str, files: &[String]) -> Result<bool, String> {
    let mut parts = METADATA_COMMAND.split(' ');
    let mut command = tokio::process::Command::new(parts.next().unwrap_or_default());
    command.args(parts).current_dir(repo).kill_on_drop(true);
    let out = tokio::time::timeout(METADATA_TIMEOUT, command.output())
        .await
        .map_err(|_| "cargo metadata took too long".to_string())?
        .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    let graph = parse_crates(&String::from_utf8_lossy(&out.stdout))?;
    Ok(!graph.affected(files, &parse_rules(rules)?)?.is_empty())
}

pub fn name_commits(commits: &[String]) -> String {
    let mut named: Vec<&str> = commits
        .iter()
        .take(MAX_NAMED_COMMITS)
        .map(String::as_str)
        .collect();
    let more = format!("and {} more", commits.len().saturating_sub(named.len()));
    if commits.len() > named.len() {
        named.push(&more);
    }
    named.join(", ")
}

pub async fn check_base_push(repo: &Path, base_branch: &str) -> Result<(), String> {
    if base_branch != PROTECTED_BRANCH {
        return Ok(());
    }
    let remote_ref = format!("refs/remotes/origin/{base_branch}");
    let Ok(remote) = resolve_commit(repo, &remote_ref).await else {
        return Ok(());
    };
    let Some(rules) = read_file_at(repo, &remote, MERGE_GATE_PATH).await? else {
        return Ok(());
    };
    let tip = resolve_commit(repo, &format!("refs/heads/{base_branch}")).await?;
    let untested = untested_since(repo, &remote, &tip).await?;
    if untested.commits.is_empty() {
        return Ok(());
    }
    match needs_tests(repo, &rules, &untested.files).await {
        Ok(false) => return Ok(()),
        Ok(true) => {}
        Err(e) => eprintln!("[gate] could not tell which crates changed: {e}"),
    }
    Err(format!(
        "{base_branch} has untested commits ({}). Run `git push origin {base_branch}` in a terminal to test and push them",
        name_commits(&untested.commits)
    ))
}

/// why: only this repository's own hook repeats the receipt check, so other hooks still run.
pub async fn is_hook_installed(repo: &Path) -> bool {
    run_git(repo, &["config", "--get", "core.hooksPath"])
        .await
        .is_ok_and(|path| path.trim() == HOOKS_PATH)
}
