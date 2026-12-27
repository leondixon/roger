use anyhow::{Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;

const LOCK_FILE: &str = "roger-app.lock";
/// why: a named pipe has no length limit on its path, which a socket in a deep data folder would hit.
const SHOW_PIPE: &str = "roger-app.show";

pub enum Claim {
    Claimed(InstanceLock),
    HeldByRoger,
    HeldByElectron,
}

pub struct InstanceLock {
    _lock: File,
    show_requests: File,
}

/// why: the system drops a file lock when its process ends however it ends, and Rust opens files
/// close-on-exec, so neither a crash nor the backend can leave the folder locked.
pub fn claim(data_dir: &Path) -> Result<Claim> {
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("failed to create {}", data_dir.display()))?;
    let path = data_dir.join(LOCK_FILE);
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    // SAFETY: the descriptor belongs to `lock`, which is open for the whole call.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == ErrorKind::WouldBlock {
            return Ok(Claim::HeldByRoger);
        }
        return Err(error).with_context(|| format!("failed to lock {}", path.display()));
    }
    if electron_is_running(data_dir) {
        return Ok(Claim::HeldByElectron);
    }
    Ok(Claim::Claimed(InstanceLock {
        _lock: lock,
        show_requests: open_show_pipe(&data_dir.join(SHOW_PIPE))?,
    }))
}

/// why: Electron's own single-instance lock is a socket that only answers while it runs.
fn electron_is_running(data_dir: &Path) -> bool {
    let link = data_dir.join("SingletonSocket");
    let socket = std::fs::read_link(&link).map_or_else(|_| link.clone(), |to| data_dir.join(to));
    UnixStream::connect(socket).is_ok()
}

fn open_show_pipe(path: &Path) -> Result<File> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .context("the data folder's path has a NUL byte")?;
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != ErrorKind::AlreadyExists {
            return Err(error).with_context(|| format!("failed to create {}", path.display()));
        }
    }
    // why: holding the writing end too means a read waits for the next request instead of ending.
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))
}

pub fn ask_to_show(data_dir: &Path) -> Result<()> {
    let path = data_dir.join(SHOW_PIPE);
    let mut pipe = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    anyhow::ensure!(
        pipe.metadata()?.file_type().is_fifo(),
        "{} is not a pipe",
        path.display()
    );
    pipe.write_all(b"1")
        .context("failed to ask the running Roger to show itself")
}

impl InstanceLock {
    pub fn on_show_request(&self, show: impl Fn() + Send + 'static) -> Result<()> {
        let mut requests = self
            .show_requests
            .try_clone()
            .context("failed to watch for other launches")?;
        std::thread::spawn(move || {
            let mut asked = [0; 64];
            while requests.read(&mut asked).is_ok_and(|read| read > 0) {
                show();
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;
    use std::time::Duration;

    fn claimed(dir: &Path) -> InstanceLock {
        match claim(dir).unwrap() {
            Claim::Claimed(lock) => lock,
            Claim::HeldByRoger => panic!("held by Roger"),
            Claim::HeldByElectron => panic!("held by Electron"),
        }
    }

    #[test]
    fn one_roger_per_data_folder() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let held = claimed(first.path());
        assert!(matches!(claim(first.path()).unwrap(), Claim::HeldByRoger));
        let _other_folder = claimed(second.path());

        // why: a backend that outlives a crashed app must not keep the folder locked.
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        drop(held);
        // why: a program another test is starting holds a copy of the lock until it has started.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut again = claim(first.path()).unwrap();
        while matches!(again, Claim::HeldByRoger) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            again = claim(first.path()).unwrap();
        }
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(matches!(again, Claim::Claimed(_)));
    }

    #[test]
    fn a_second_launch_reaches_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let held = claimed(dir.path());
        let (shown, requests) = mpsc::channel();
        ask_to_show(dir.path()).unwrap();
        held.on_show_request(move || shown.send(()).unwrap())
            .unwrap();
        requests.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_running_electron_app_is_noticed_and_a_crashed_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        // why: Electron links to a socket in a short temporary path, as a deep one does not fit.
        let socket = std::path::PathBuf::from(format!("/tmp/rgr-{}.sock", std::process::id()));
        let electron = UnixListener::bind(&socket).unwrap();
        std::os::unix::fs::symlink(&socket, dir.path().join("SingletonSocket")).unwrap();
        assert!(matches!(claim(dir.path()).unwrap(), Claim::HeldByElectron));

        drop(electron);
        let after_crash = claim(dir.path()).unwrap();
        std::fs::remove_file(&socket).unwrap();
        assert!(matches!(after_crash, Claim::Claimed(_)));
    }
}
