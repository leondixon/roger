use std::path::Path;

pub enum CloneError {
    Unsupported(String),
    Failed(String),
}

#[cfg(target_os = "macos")]
pub fn clone_tree(source: &Path, dest: &Path) -> Result<(), CloneError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = |p: &Path| {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|e| CloneError::Failed(format!("path {}: {e}", p.display())))
    };
    let (from, to) = (c_path(source)?, c_path(dest)?);
    // SAFETY: both are NUL-terminated strings that outlive the call.
    if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        let error = std::io::Error::last_os_error();
        let message = format!("clone {}: {error}", source.display());
        return Err(match error.raw_os_error() {
            Some(libc::ENOTSUP | libc::EXDEV) => CloneError::Unsupported(message),
            _ => CloneError::Failed(message),
        });
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn clone_tree(source: &Path, dest: &Path) -> Result<(), CloneError> {
    let failed = |what: &str, path: &Path, e: std::io::Error| {
        CloneError::Failed(format!("{what} {}: {e}", path.display()))
    };
    let meta = std::fs::symlink_metadata(source).map_err(|e| failed("stat", source, e))?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        let link = std::fs::read_link(source).map_err(|e| failed("readlink", source, e))?;
        return std::os::unix::fs::symlink(link, dest).map_err(|e| failed("symlink", dest, e));
    }
    if kind.is_dir() {
        std::fs::create_dir(dest).map_err(|e| failed("create", dest, e))?;
        let entries = std::fs::read_dir(source).map_err(|e| failed("read", source, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| failed("read", source, e))?;
            clone_tree(&entry.path(), &dest.join(entry.file_name()))?;
        }
        std::fs::set_permissions(dest, meta.permissions()).map_err(|e| failed("chmod", dest, e))?;
        if let Ok(dir) = std::fs::File::open(dest) {
            let _ = dir.set_times(file_times(&meta));
        }
        return Ok(());
    }
    clone_file(source, dest, &meta)
}

#[cfg(target_os = "linux")]
fn file_times(meta: &std::fs::Metadata) -> std::fs::FileTimes {
    let mut times = std::fs::FileTimes::new();
    if let Ok(modified) = meta.modified() {
        times = times.set_modified(modified);
    }
    if let Ok(accessed) = meta.accessed() {
        times = times.set_accessed(accessed);
    }
    times
}

#[cfg(target_os = "linux")]
fn clone_file(source: &Path, dest: &Path, meta: &std::fs::Metadata) -> Result<(), CloneError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let failed = |what: &str, path: &Path, e: std::io::Error| {
        CloneError::Failed(format!("{what} {}: {e}", path.display()))
    };
    let src = std::fs::File::open(source).map_err(|e| failed("open", source, e))?;
    let dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(meta.mode() & 0o7777)
        .open(dest)
        .map_err(|e| failed("create", dest, e))?;
    if meta.len() > 0 {
        ficlone(dst.as_raw_fd(), src.as_raw_fd()).map_err(|e| {
            let message = format!("reflink {}: {e}", source.display());
            match e.raw_os_error() {
                Some(
                    libc::EOPNOTSUPP | libc::EXDEV | libc::EINVAL | libc::ENOTTY | libc::ENOSYS,
                ) => CloneError::Unsupported(message),
                _ => CloneError::Failed(message),
            }
        })?;
    }
    dst.set_times(file_times(meta))
        .map_err(|e| failed("set times", dest, e))
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn ficlone(dst: std::os::fd::RawFd, src: std::os::fd::RawFd) -> std::io::Result<()> {
    const FICLONE: u32 = 0x4004_9409;
    // SAFETY: both descriptors are open for the duration of the call and FICLONE takes a plain fd.
    if unsafe { libc::ioctl(dst, FICLONE as _, src) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "x86_64", target_arch = "aarch64"))
))]
fn ficlone(_dst: std::os::fd::RawFd, _src: std::os::fd::RawFd) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EOPNOTSUPP))
}
