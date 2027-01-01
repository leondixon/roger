//! Keeps sandbox mode off real data, and keeps a sandbox from outliving the backend that started it.

#[cfg(feature = "desktop")]
use std::os::unix::fs::MetadataExt;
#[cfg(feature = "desktop")]
use std::path::{Path, PathBuf};
use std::time::Duration;

const SHUTDOWN_GRACE: Duration = Duration::from_millis(2500);

/// Refuses to run sandbox mode on anything but a sandbox's own data folder.
#[cfg(feature = "desktop")]
pub fn check_data_dir(data_dir: &Path) -> Result<(), String> {
    check_against(data_dir, &live_data_dirs())
}

#[cfg(feature = "desktop")]
fn check_against(data_dir: &Path, live_dirs: &[PathBuf]) -> Result<(), String> {
    if live_dirs.iter().any(|live| same_folder(data_dir, live)) {
        return Err(format!(
            "Refusing to start a sandbox on {}: it is the live Roger data folder",
            data_dir.display()
        ));
    }
    // `..` follows a symlinked data folder to its real parent; `parent()` covers one not made yet.
    let root = if data_dir.exists() {
        data_dir.join("..")
    } else {
        data_dir.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    let marker = root.join("sandbox.json");
    if !marker.is_file() {
        return Err(format!(
            "Refusing to start a sandbox on {}: the sandbox marker {} is missing",
            data_dir.display(),
            marker.display()
        ));
    }
    Ok(())
}

/// By device and inode, so symlinks and macOS's case-insensitive names cannot slip past.
#[cfg(feature = "desktop")]
fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => a == b,
    }
}

/// HOME is redirected inside a sandbox, so the user's real home comes from the password database.
#[cfg(feature = "desktop")]
fn live_data_dirs() -> Vec<PathBuf> {
    dirs::data_dir()
        .into_iter()
        .chain(account_home().map(|home| home.join("Library/Application Support")))
        .map(|dir| dir.join("Clankers"))
        .collect()
}

#[cfg(feature = "desktop")]
fn account_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;

    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: `libc::passwd` is a plain C struct of integers and pointers where all-zeroes is valid.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: `entry`, `buffer`, and `found` are valid writable allocations for the duration of `getpwuid_r`.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: `getpwuid_r` succeeded with non-null `found` and `entry.pw_dir`, pointing to a NUL-terminated string in `buffer`.
    let home = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(home.to_bytes())))
}

/// Resolves when the launcher's end of stdin closes.
pub async fn launcher_gone() {
    let (closed, wait) = tokio::sync::oneshot::channel();
    // A plain thread: a pending `tokio::io::stdin` read would hold up runtime shutdown.
    std::thread::spawn(move || {
        // A broken pipe means the launcher is gone just as much as a clean end of file does.
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = closed.send(());
    });
    let _ = wait.await;
}

/// Open WebSockets would otherwise hold graceful shutdown for ever. A sandbox's data is
/// disposable, so cutting it off costs nothing.
pub fn force_exit_soon() {
    force_exit_after(SHUTDOWN_GRACE);
}

pub fn force_exit_after(grace: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(grace);
        std::process::exit(0);
    });
}

#[cfg(test)]
#[cfg(feature = "desktop")]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_a_marked_sandbox_that_is_not_the_live_folder() {
        let base = std::env::temp_dir().join(format!("sandbox-guard-{}", uuid::Uuid::new_v4()));
        let live = base.join("live/Clankers");
        let data = base.join("root/data");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let live_dirs = [live.clone()];

        let unmarked = check_against(&data, &live_dirs).unwrap_err();
        assert!(unmarked.contains("sandbox.json"), "{unmarked}");

        std::fs::write(base.join("root/sandbox.json"), "{}").unwrap();
        check_against(&data, &live_dirs).unwrap();
        check_against(&base.join("root/not-made-yet"), &live_dirs).unwrap();

        // A marker beside the live folder must not open it, directly or through a symlink.
        std::fs::write(base.join("live/sandbox.json"), "{}").unwrap();
        let link = base.join("root/linked");
        std::os::unix::fs::symlink(&live, &link).unwrap();
        for target in [&live, &link] {
            let refused = check_against(target, &live_dirs).unwrap_err();
            assert!(refused.contains("live Roger data folder"), "{refused}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn knows_the_live_folder_even_when_home_is_redirected() {
        let home = account_home().expect("the current user has a home folder");
        assert!(live_data_dirs().contains(&home.join("Library/Application Support/Clankers")));
    }
}
