//! Hands addresses and files to other apps.

use crate::url_policy::is_allowed_external_url;
use anyhow::{bail, Result};
use std::path::Path;

/// Opens a web or `claude:` address in its default app. Any other scheme is refused.
pub fn open_external(url: &str) -> Result<()> {
    let url = url.trim();
    if !is_allowed_external_url(url) {
        bail!("{url:?} is not a web address that Roger may open");
    }
    platform::open_url(url)
}

pub fn open_path(path: &Path) -> Result<()> {
    require_existing(path)?;
    platform::open_path(path)
}

pub fn reveal_in_finder(path: &Path) -> Result<()> {
    require_existing(path)?;
    platform::reveal(path)
}

fn require_existing(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        bail!("{} does not exist", path.display());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod platform {
    use anyhow::{anyhow, bail, Result};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSArray, NSString, NSURL};
    use std::path::Path;

    pub fn open_url(url: &str) -> Result<()> {
        let target = NSURL::URLWithString(&NSString::from_str(url))
            .ok_or_else(|| anyhow!("macOS cannot parse the address {url:?}"))?;
        if !NSWorkspace::sharedWorkspace().openURL(&target) {
            bail!("no app could open {url}");
        }
        Ok(())
    }

    pub fn open_path(path: &Path) -> Result<()> {
        if !NSWorkspace::sharedWorkspace().openURL(&file_url(path)) {
            bail!("no app could open {}", path.display());
        }
        Ok(())
    }

    pub fn reveal(path: &Path) -> Result<()> {
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[file_url(path)]));
        Ok(())
    }

    fn file_url(path: &Path) -> objc2::rc::Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use crate::ShellError;
    use anyhow::Result;
    use std::path::Path;

    pub fn open_url(_url: &str) -> Result<()> {
        Err(ShellError::Unsupported("opening links").into())
    }

    pub fn open_path(_path: &Path) -> Result<()> {
        Err(ShellError::Unsupported("opening files").into())
    }

    pub fn reveal(_path: &Path) -> Result<()> {
        Err(ShellError::Unsupported("showing files in a file manager").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_unsafe_addresses_and_missing_files_before_any_app_opens() {
        assert!(open_external("file:///etc/passwd").is_err());
        assert!(open_external("javascript:alert(1)").is_err());
        assert!(open_path(Path::new("/nonexistent/roger")).is_err());
        assert!(reveal_in_finder(Path::new("/nonexistent/roger")).is_err());
    }
}
