//! The seatbelt (`sandbox-exec`) profile a sandbox runs under.

use std::path::{Path, PathBuf};

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Something under an otherwise unreadable folder that the sandbox needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readable {
    File(PathBuf),
    Folder(PathBuf),
}

/// All paths must be canonical: seatbelt matches the resolved path.
pub struct Profile<'a> {
    /// This sandbox's own folder.
    pub root: &'a Path,
    /// The folder holding every sandbox's folder.
    pub roots: &'a Path,
    pub home: &'a Path,
    /// The user's temp folder.
    pub temp: &'a Path,
    pub readable: &'a [Readable],
    pub port: u16,
    pub proxy_port: u16,
}

fn quote(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .filter(|text| !text.chars().any(char::is_control))
        .ok_or_else(|| format!("Path cannot go in a sandbox profile: {}", path.display()))?;
    Ok(format!(
        "\"{}\"",
        text.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

impl Profile<'_> {
    pub fn render(&self) -> Result<String, String> {
        let Self {
            port, proxy_port, ..
        } = self;
        let root = quote(self.root)?;
        let roots = quote(self.roots)?;
        let home = quote(self.home)?;
        let temp = quote(self.temp)?;
        let keychains = quote(&self.home.join("Library/Keychains"))?;
        let record = quote(&self.root.join("sandbox.json"))?;
        let profile = quote(&self.root.join("profile.sb"))?;
        let mut readable = format!("(subpath {keychains})");
        for item in self.readable {
            let (filter, path) = match item {
                Readable::File(path) => ("literal", path),
                Readable::Folder(path) => ("subpath", path),
            };
            readable.push_str(&format!(" ({filter} {})", quote(path)?));
        }
        // Seatbelt takes the last matching rule, so each allow follows the deny it narrows.
        Ok(format!(
            r#"(version 1)
(allow default)
(deny network*)
(allow network-bind network-inbound (local ip "localhost:{port}"))
(allow network-outbound (remote ip "localhost:{port}") (remote ip "localhost:{proxy_port}"))
; Nothing outside the sandbox may be asked to act for it, signalled or inspected.
(deny lsopen)
(deny appleevent-send)
(deny job-creation)
(deny mach-lookup (global-name "com.apple.pasteboard.1"))
(deny signal)
(allow signal (target same-sandbox))
(deny process-info*)
(allow process-info* (target same-sandbox))
(deny file-write*)
(allow file-write* (subpath {root}) (subpath "/dev"))
(deny file-write* (literal {record}) (literal {profile}))
(deny file-read-data (subpath {home}) (subpath "/private/tmp") (subpath {temp}))
(deny file-read* (subpath {roots}))
(allow file-read-metadata (literal {roots}))
(allow file-read* file-read-data (subpath {root}))
(allow file-read-data {readable})
"#
        ))
    }
}
