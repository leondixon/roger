//! Cleanup of processes an agent turn leaves behind, e.g. a test run started by a Stop hook.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::process::Command;

const TERM_GRACE: Duration = Duration::from_secs(2);
const TERM_POLL: Duration = Duration::from_millis(50);
pub const CHAT_ID_ENV: &str = "ROGER_CHAT_ID";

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

// why: snapshots leave this backend's children to their owners, except `snapshot_tree`'s process
// and whatever carries the tag of the chat being stopped.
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

fn own_lineage(table: &HashMap<u32, ProcessRow>, own_pid: u32) -> HashSet<u32> {
    let mut lineage = HashSet::from([own_pid]);
    let mut current = own_pid;
    while let Some(row) = table.get(&current) {
        if !lineage.insert(row.ppid) {
            break;
        }
        current = row.ppid;
    }
    lineage
}

#[cfg(target_os = "macos")]
fn environment_contains(procargs: &[u8], entry: &[u8]) -> bool {
    let Some((argc, rest)) = procargs.split_first_chunk::<4>() else {
        return false;
    };
    let Ok(argc) = usize::try_from(i32::from_ne_bytes(*argc)) else {
        return false;
    };
    let Some(exec_path_end) = rest.iter().position(|&byte| byte == 0) else {
        return false;
    };
    let rest = &rest[exec_path_end..];
    let Some(argv_start) = rest.iter().position(|&byte| byte != 0) else {
        return false;
    };
    rest[argv_start..]
        .split(|&byte| byte == 0)
        .skip(argc)
        .take_while(|variable| !variable.is_empty())
        .any(|variable| variable == entry)
}

#[cfg(target_os = "macos")]
fn max_procargs_len() -> std::io::Result<usize> {
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut value: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: `value` is a c_int and `len` holds its size.
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            (&mut value as *mut libc::c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(usize::try_from(value).unwrap_or_default())
}

#[cfg(target_os = "macos")]
fn pids_with_env(pids: impl Iterator<Item = u32>, entry: &str) -> Vec<u32> {
    let mut buffer = match max_procargs_len() {
        Ok(len) => vec![0u8; len],
        Err(e) => {
            eprintln!("[process_tree] cannot size the process argument buffer: {e}");
            return Vec::new();
        }
    };
    pids.filter(|&pid| {
        let Ok(raw_pid) = libc::c_int::try_from(pid) else {
            return false;
        };
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, raw_pid];
        let mut len = buffer.len();
        // SAFETY: `len` is the size of `buffer`, so the kernel writes no further than it.
        let status = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buffer.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        // why: the kernel refuses other users' processes and some system binaries.
        status == 0 && environment_contains(&buffer[..len], entry.as_bytes())
    })
    .collect()
}

#[cfg(any(target_os = "linux", test))]
fn nul_environ_contains(environ: &[u8], entry: &[u8]) -> bool {
    !entry.is_empty() && environ.split(|&byte| byte == 0).any(|var| var == entry)
}

#[cfg(target_os = "linux")]
fn pids_with_env(pids: impl Iterator<Item = u32>, entry: &str) -> Vec<u32> {
    let target: HashSet<u32> = pids.collect();
    if target.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let needle = entry.as_bytes();
    let mut matched = Vec::new();
    for dir_entry in entries.flatten() {
        let Some(pid) = dir_entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if !target.contains(&pid) {
            continue;
        }
        let Ok(bytes) = std::fs::read(dir_entry.path().join("environ")) else {
            continue;
        };
        if nul_environ_contains(&bytes, needle) {
            matched.push(pid);
        }
    }
    matched
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn pids_with_env(_pids: impl Iterator<Item = u32>, _entry: &str) -> Vec<u32> {
    Vec::new()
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
                // SAFETY: `pid > 1` is a positive descendant PID from the process snapshot.
                unsafe {
                    libc::kill(pid, signal);
                }
            }
        }
    }
}

impl ProcessSnapshot {
    pub async fn include_tagged(&mut self, chat_id: &str) {
        // why: a backend that carries the tag hands it to everything it starts, terminals too.
        if chat_id.is_empty() || std::env::var(CHAT_ID_ENV).is_ok_and(|own| own == chat_id) {
            return;
        }
        let table = process_table().await;
        let own = own_lineage(&table, std::process::id());
        let others = table.keys().copied().filter(|pid| !own.contains(pid));
        for pid in pids_with_env(others, &format!("{CHAT_ID_ENV}={chat_id}")) {
            let Some(row) = table.get(&pid) else {
                continue;
            };
            let id = ProcessId {
                pid,
                started: row.started.clone(),
            };
            if !self.members.contains(&id) {
                self.members.push(id);
            }
        }
    }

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
#[cfg_attr(
    target_os = "macos",
    expect(clippy::unwrap_used, reason = "test helpers")
)]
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

    #[cfg(target_os = "macos")]
    fn long_lived(tag: Option<&str>, cwd: &std::path::Path) -> tokio::process::Child {
        let mock = crate::agent_registry::resolve_mock_acp_binary()
            .expect("run `cargo build --bin roger-mock-acp` first");
        let mut cmd = Command::new(mock);
        cmd.current_dir(cwd).stdin(Stdio::piped()).kill_on_drop(true);
        match tag {
            Some(tag) => cmd.env(CHAT_ID_ENV, tag),
            None => cmd.env_remove(CHAT_ID_ENV),
        };
        cmd.spawn().unwrap()
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn tagged_orphan_is_killed_and_its_neighbours_survive() {
        let id = format!("otask_{}", uuid::Uuid::new_v4());
        let dir = std::env::temp_dir().join(format!("roger-tag-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = crate::agent_registry::resolve_mock_acp_binary()
            .expect("run `cargo build --bin roger-mock-acp` first");
        let launcher = Command::new("/bin/sh")
            .args(["-c", "sleep 20 2>/dev/null | \"$0\" >/dev/null 2>&1 & echo $!"])
            .arg(mock)
            .current_dir(&dir)
            .env(CHAT_ID_ENV, &id)
            .output()
            .await
            .unwrap();
        let orphan: u32 = String::from_utf8_lossy(&launcher.stdout)
            .trim()
            .parse()
            .unwrap();
        let mut untagged = long_lived(None, &dir);
        let mut other_thread = long_lived(Some(&format!("{id}-other")), &dir);
        assert_eq!(process_table().await[&orphan].ppid, 1);

        let mut snapshot = ProcessSnapshot::default();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !snapshot.members.iter().any(|m| m.pid == orphan) {
                snapshot.include_tagged(&id).await;
                tokio::time::sleep(TERM_POLL).await;
            }
        })
        .await
        .expect("the orphan should be found by its tag");
        assert!(!snapshot
            .members
            .iter()
            .any(|m| Some(m.pid) == untagged.id() || Some(m.pid) == other_thread.id()));
        snapshot.terminate().await;

        assert!(start_time(orphan).await.is_none());
        assert!(untagged.try_wait().unwrap().is_none());
        assert!(other_thread.try_wait().unwrap().is_none());

        untagged.kill().await.unwrap();
        other_thread.kill().await.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_an_exact_environment_entry_matches_the_tag() {
        let mut procargs = 2i32.to_ne_bytes().to_vec();
        procargs.extend_from_slice(b"/bin/tool\0\0\0tool\0ROGER_CHAT_ID=argv\0ROGER_CHAT_ID=env\0\0ROGER_CHAT_ID=after\0");
        assert!(environment_contains(&procargs, b"ROGER_CHAT_ID=env"));
        assert!(!environment_contains(&procargs, b"ROGER_CHAT_ID=en"));
        assert!(!environment_contains(&procargs, b"ROGER_CHAT_ID=argv"));
        assert!(!environment_contains(&procargs, b"ROGER_CHAT_ID=after"));
    }

    #[test]
    fn nul_environ_matches_only_exact_entries() {
        let environ = b"PATH=/usr/bin\0ROGER_CHAT_ID=abc-123\0HOME=/home/user\0";
        assert!(nul_environ_contains(environ, b"ROGER_CHAT_ID=abc-123"));
        assert!(nul_environ_contains(environ, b"PATH=/usr/bin"));
        assert!(!nul_environ_contains(environ, b"ROGER_CHAT_ID=abc-12"));
        assert!(!nul_environ_contains(environ, b"ROGER_CHAT_ID=abc-1234"));
        assert!(!nul_environ_contains(environ, b""));
        assert!(!nul_environ_contains(b"", b"ROGER_CHAT_ID=abc-123"));
    }

    #[test]
    fn own_lineage_covers_every_ancestor() {
        let row = |ppid| ProcessRow {
            ppid,
            started: String::new(),
        };
        let table = HashMap::from([(30, row(20)), (20, row(1)), (1, row(0)), (40, row(20))]);
        assert_eq!(own_lineage(&table, 30), HashSet::from([30, 20, 1, 0]));
    }
}
