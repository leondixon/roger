//! CPU and memory use of the app, in the shape of Electron's `perfSample.cjs`.

use anyhow::Result;
use roger_core::PerfSample;

/// `is_software_rendered` says that the GPU adapter is a CPU fallback.
///
/// `gpu` is always empty: Electron draws in a separate GPU process, and this app draws in its own.
pub fn sample(is_software_rendered: bool) -> Result<PerfSample> {
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as u64;
    let software = if is_software_rendered {
        ["canvas", "compositing", "raster"]
            .map(String::from)
            .to_vec()
    } else {
        Vec::new()
    };
    Ok(PerfSample {
        at_ms,
        renderer: Some(platform::own_usage()?),
        gpu: None,
        software,
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use anyhow::{bail, Result};
    use roger_core::PerfProcessUsage;
    use std::mem::{size_of, MaybeUninit};

    pub fn own_usage() -> Result<PerfProcessUsage> {
        let pid = std::process::id();
        let mut usage = MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: getrusage fills the whole struct when it returns 0.
        let usage = unsafe {
            if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            usage.assume_init()
        };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + f64::from(t.tv_usec) / 1e6;

        let mut task = MaybeUninit::<libc::proc_taskinfo>::uninit();
        let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
        // SAFETY: the buffer is as large as the size passed, and the kernel fills all of it when it
        // returns that size.
        let task = unsafe {
            let written = libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTASKINFO,
                0,
                task.as_mut_ptr().cast(),
                size,
            );
            if written != size {
                bail!(
                    "macOS did not report memory use: {}",
                    std::io::Error::last_os_error()
                );
            }
            task.assume_init()
        };
        Ok(PerfProcessUsage {
            pid,
            cpu_seconds: seconds(usage.ru_utime) + seconds(usage.ru_stime),
            memory_mb: task.pti_resident_size as f64 / (1024.0 * 1024.0),
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use crate::ShellError;
    use anyhow::Result;
    use roger_core::PerfProcessUsage;

    pub fn own_usage() -> Result<PerfProcessUsage> {
        Err(ShellError::Unsupported("performance samples").into())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn samples_have_the_electron_shape_and_grow_with_work() {
        let before = sample(false).unwrap();
        let started = std::time::Instant::now();
        while started.elapsed().as_millis() < 30 {
            std::hint::black_box(started.elapsed());
        }
        let after = sample(true).unwrap();
        let usage = |s: &PerfSample| s.renderer.clone().unwrap();
        assert!(usage(&after).cpu_seconds > usage(&before).cpu_seconds);
        assert!(usage(&after).memory_mb > 1.0);

        let json = serde_json::to_value(&after).unwrap();
        let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["atMs", "gpu", "renderer", "software"]);
        assert_eq!(json["renderer"]["pid"], std::process::id());
        assert_eq!(
            json["software"],
            serde_json::json!(["canvas", "compositing", "raster"])
        );
    }
}
