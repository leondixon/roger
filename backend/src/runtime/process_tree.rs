//! Cleanup of processes an agent turn leaves behind, e.g. a test run started by a Stop hook.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::process::Command;

const TERM_GRACE: Duration = Duration::from_secs(2);
const TERM_POLL: Duration = Duration::from_millis(50);

/// The start time guards against signalling an unrelated process that reused the pid.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcessId {
    pid: u32,
    started: String,
}

struct ProcessRow {
    ppid: u32,
    started: String,
}

/// Everything running below some of this backend's children. The children are never signalled.
/// ([`snapshot_tree`] is the exception: it takes one process and all of it.)
#[derive(Debug, Default)]
pub struct ProcessSnapshot {
    roots: Vec<ProcessId>,
    members: Vec<ProcessId>,
}

async fn process_table() -> HashMap<u32, ProcessRow> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid=,state=,lstart="])
        // Start times are compared across backend restarts, whatever their locale.
        .env("LC_ALL", "C")
        .kill_on_drop(true)
        .output()
        .await;
    let stdout = match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).to_string(),
        Ok(out) => {
            eprintln!("[process_tree] ps exited with {}", out.status);
            return HashMap::new();
        }
        Err(e) => {
            eprintln!("[process_tree] failed to run ps: {e}");
            return HashMap::new();
        }
    };
    stdout
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            // A zombie has already exited and only waits to be reaped.
            if fields.next()?.starts_with('Z') {
                return None;
            }
            let started = fields.collect::<Vec<_>>().join(" ");
            Some((pid, ProcessRow { ppid, started }))
        })
        .collect()
}

fn descendants(table: &HashMap<u32, ProcessRow>, parents: &[u32]) -> Vec<ProcessId> {
    let mut seen: HashSet<u32> = parents.iter().copied().collect();
    let mut frontier = parents.to_vec();
    let mut found = Vec::new();
    while let Some(parent) = frontier.pop() {
        for (&pid, row) in table.iter().filter(|(_, row)| row.ppid == parent) {
            if seen.insert(pid) {
                frontier.push(pid);
                found.push(ProcessId {
                    pid,
                    started: row.started.clone(),
                });
            }
        }
    }
    found
}

fn is_running(table: &HashMap<u32, ProcessRow>, id: &ProcessId) -> bool {
    table
        .get(&id.pid)
        .is_some_and(|row| row.started == id.started)
}

pub async fn snapshot_descendants(child_pids: &[u32]) -> ProcessSnapshot {
    if child_pids.is_empty() {
        return ProcessSnapshot::default();
    }
    let table = process_table().await;
    let roots: Vec<ProcessId> = child_pids
        .iter()
        .filter_map(|&pid| {
            let row = table
                .get(&pid)
                .filter(|row| row.ppid == std::process::id())?;
            Some(ProcessId {
                pid,
                started: row.started.clone(),
            })
        })
        .collect();
    let root_pids: Vec<u32> = roots.iter().map(|r| r.pid).collect();
    ProcessSnapshot {
        members: descendants(&table, &root_pids),
        roots,
    }
}

/// When a running process started, which tells it apart from a later one with the same pid.
pub async fn start_time(pid: u32) -> Option<String> {
    process_table().await.remove(&pid).map(|row| row.started)
}

/// A process this backend need not have spawned, plus everything below it. Empty when the pid
/// now belongs to something else. Unlike a child snapshot, terminating it includes the process.
pub async fn snapshot_tree(pid: u32, started: &str) -> ProcessSnapshot {
    let table = process_table().await;
    let root = ProcessId {
        pid,
        started: started.to_string(),
    };
    if !is_running(&table, &root) {
        return ProcessSnapshot::default();
    }
    let mut members = descendants(&table, &[pid]);
    members.push(root);
    ProcessSnapshot {
        roots: Vec::new(),
        members,
    }
}

#[cfg(unix)]
fn send_signal(targets: &[ProcessId], signal: i32) {
    for target in targets {
        if let Ok(pid) = i32::try_from(target.pid) {
            if pid > 1 {
                unsafe {
                    libc::kill(pid, signal);
                }
            }
        }
    }
}

impl ProcessSnapshot {
    /// SIGTERM, a short grace, then SIGKILL for whatever is still running.
    #[cfg(unix)]
    pub async fn terminate(self) {
        if self.roots.is_empty() && self.members.is_empty() {
            return;
        }
        let table = process_table().await;
        let mut targets: Vec<ProcessId> = self
            .members
            .into_iter()
            .filter(|id| is_running(&table, id))
            .collect();
        // Includes whatever was started after the snapshot.
        let parents: Vec<u32> = self
            .roots
            .iter()
            .filter(|id| is_running(&table, id))
            .chain(&targets)
            .map(|id| id.pid)
            .collect();
        for id in descendants(&table, &parents) {
            if !targets.contains(&id) {
                targets.push(id);
            }
        }
        send_signal(&targets, libc::SIGTERM);
        let deadline = tokio::time::Instant::now() + TERM_GRACE;
        while !targets.is_empty() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(TERM_POLL).await;
            let table = process_table().await;
            targets.retain(|id| is_running(&table, id));
        }
        send_signal(&targets, libc::SIGKILL);
    }

    #[cfg(not(unix))]
    pub async fn terminate(self) {}
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    #[tokio::test]
    async fn terminate_kills_descendants_and_nothing_else() {
        let mut bystander = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        // The grandchild ignores SIGTERM, so it also exercises the SIGKILL fallback.
        let mut agent = Command::new("sh")
            .args([
                "-c",
                "sh -c \"trap '' TERM; sleep 30\" & echo $!; wait; sleep 30",
            ])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(agent.stdout.take().unwrap()).lines();
        let grandchild: u32 = lines
            .next_line()
            .await
            .unwrap()
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        let snapshot = snapshot_descendants(&[agent.id().unwrap()]).await;
        assert!(snapshot.members.iter().any(|m| m.pid == grandchild));
        snapshot.terminate().await;

        tokio::time::timeout(Duration::from_secs(5), async {
            while process_table().await.contains_key(&grandchild) {
                tokio::time::sleep(TERM_POLL).await;
            }
        })
        .await
        .expect("grandchild should be killed");
        assert!(
            agent.try_wait().unwrap().is_none(),
            "the child itself is left to its owner"
        );
        assert!(bystander.try_wait().unwrap().is_none());

        // A pid that is not our own child is never walked.
        let foreign = snapshot_descendants(&[1]).await;
        assert!(foreign.roots.is_empty() && foreign.members.is_empty());

        agent.kill().await.unwrap();
        bystander.kill().await.unwrap();
    }
}
