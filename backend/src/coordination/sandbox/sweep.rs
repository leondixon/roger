//! What the process tree misses: once a sandboxed backend has died, its agents and their shells are
//! reparented, often into process groups of their own. They still sit in the sandbox's folder.

use std::path::Path;

/// SIGKILLs every process of this user whose current directory is inside `root`, until none are
/// left. `root` is unique to one sandbox, so nothing unrelated can be in it.
#[cfg(target_os = "macos")]
pub async fn kill_processes_in(root: &Path) {
    const ROUNDS: u32 = 40;
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

    // Never through a link: what it points at is not a sandbox.
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return;
    }
    // The kernel reports resolved paths.
    let Ok(root) = root.canonicalize() else {
        return;
    };
    for _ in 0..ROUNDS {
        let found = macos::processes_in(&root);
        if found.is_empty() {
            return;
        }
        for pid in found {
            // SAFETY: a plain syscall; a process that has just exited only returns ESRCH.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
        tokio::time::sleep(PAUSE).await;
    }
    eprintln!(
        "[sandbox] processes are still running in {}",
        root.display()
    );
}

#[cfg(not(target_os = "macos"))]
pub async fn kill_processes_in(_root: &Path) {}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::OsString;
    use std::mem::{size_of, size_of_val};
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    pub fn processes_in(root: &Path) -> Vec<libc::pid_t> {
        let own = std::process::id() as libc::pid_t;
        all_pids()
            .into_iter()
            .filter(|&pid| pid > 1 && pid != own)
            .filter(|&pid| current_dir(pid).is_some_and(|dir| dir.starts_with(root)))
            .collect()
    }

    fn all_pids() -> Vec<libc::pid_t> {
        // SAFETY: a null buffer only asks how many there are.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        // Room for processes started between the two calls.
        let mut pids = vec![0; usize::try_from(count).unwrap_or(0) + 64];
        let bytes = size_of_val(pids.as_slice()) as libc::c_int;
        // SAFETY: the buffer is `bytes` long.
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        pids.truncate(usize::try_from(filled).unwrap_or(0));
        pids
    }

    /// `None` for a process that has exited, and for other users' processes, which the kernel
    /// does not let us inspect.
    fn current_dir(pid: libc::pid_t) -> Option<PathBuf> {
        // SAFETY: a plain C struct, for which all zeroes is a valid value.
        let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        // SAFETY: the buffer is `size` long.
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                std::ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        if written != size {
            return None;
        }
        let path = info
            .pvi_cdir
            .vip_path
            .as_flattened()
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        Some(PathBuf::from(OsString::from_vec(path)))
    }
}
