use super::legacy_keychain::OldKeychain;
use super::{create_private, decode_key, Fault, Key, B64};
use base64::Engine;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DATA_DIR_KEY: &str = "mcp_secrets.key";

#[derive(Clone)]
pub(super) struct KeyPlace {
    pub path: PathBuf,
    previous: Option<PathBuf>,
    shared: bool,
    private_folder: bool,
    pub keychain: Option<Arc<dyn OldKeychain>>,
}

impl KeyPlace {
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(DATA_DIR_KEY),
            previous: None,
            shared: false,
            private_folder: false,
            keychain: None,
        }
    }

    /// why: launchd services and apps opened from the Finder don't see shell variables, so
    /// honouring `XDG_CONFIG_HOME` here would give one data folder two keys.
    #[cfg(target_os = "macos")]
    pub fn system(data_dir: &Path) -> Result<Self, Fault> {
        let home = dirs::home_dir()
            .ok_or_else(|| Fault::Other("Roger can't find your home folder".to_string()))?;
        Ok(Self::per_folder(
            &home,
            data_dir,
            Some(Arc::new(super::legacy_keychain::MacKeychain)),
        ))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn system(data_dir: &Path) -> Result<Self, Fault> {
        let xdg = std::env::var("XDG_CONFIG_HOME").ok();
        Ok(Self::shared(
            xdg.as_deref(),
            dirs::home_dir().as_deref(),
            data_dir,
        ))
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn per_folder(
        home: &Path,
        data_dir: &Path,
        keychain: Option<Arc<dyn OldKeychain>>,
    ) -> Self {
        let digest = ring::digest::digest(
            &ring::digest::SHA256,
            canonical(data_dir).as_os_str().as_encoded_bytes(),
        );
        let name: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        Self {
            path: home.join(".config/roger/keys").join(format!("{name}.key")),
            previous: None,
            shared: false,
            private_folder: true,
            keychain,
        }
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub fn shared(xdg_config_home: Option<&str>, home: Option<&Path>, data_dir: &Path) -> Self {
        let in_data_dir = data_dir.join(DATA_DIR_KEY);
        match resolve_linux_key_path(xdg_config_home, home) {
            Some(path) if path != in_data_dir => Self {
                path,
                previous: Some(in_data_dir),
                shared: true,
                private_folder: false,
                keychain: None,
            },
            _ => Self::in_data_dir(data_dir),
        }
    }

    pub fn load(&self) -> Result<Option<Key>, Fault> {
        if let Some(key) = read_key(&self.path)? {
            return Ok(Some(key));
        }
        let Some(previous) = self.previous.as_deref() else {
            return Ok(None);
        };
        let Some(old) = read_key(previous)? else {
            return read_key(&self.path);
        };
        match self.publish(&old) {
            Ok(published) => {
                if published == old {
                    let _ = fs::remove_file(previous);
                }
                Ok(Some(published))
            }
            Err(_) => {
                eprintln!(
                    "[mcp_secrets] failed to migrate the key to {}",
                    self.path.display()
                );
                Ok(Some(old))
            }
        }
    }

    pub fn publish(&self, key: &Key) -> Result<Key, Fault> {
        let failed =
            |e: std::io::Error| Fault::Other(format!("write {}: {e}", self.path.display()));
        self.make_folder()?;
        let tmp = self
            .path
            .with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
        create_private(&tmp, B64.encode(key).as_bytes()).map_err(failed)?;
        let linked = fs::hard_link(&tmp, &self.path);
        let _ = fs::remove_file(&tmp);
        match linked {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(failed(e)),
            _ => {}
        }
        read_key(&self.path)?.ok_or_else(|| Fault::KeyMissing(self.path.clone()))
    }

    pub fn make_folder(&self) -> Result<(), Fault> {
        let Some(folder) = self.path.parent() else {
            return Ok(());
        };
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        if self.private_folder {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(folder)
            .map_err(|e| Fault::Other(format!("create {}: {e}", folder.display())))
    }

    pub fn forget(&self) -> Result<(), Fault> {
        if self.shared {
            return Ok(());
        }
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Fault::Other(format!("remove {}: {e}", self.path.display())))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(any(not(target_os = "macos"), test))]
pub(super) fn resolve_linux_key_path(
    xdg_config_home: Option<&str>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(xdg).join("roger").join(DATA_DIR_KEY));
    }
    home.map(|h| h.join(".config").join("roger").join(DATA_DIR_KEY))
}

/// why: the folder may not exist yet, and its key must not change once it does.
#[cfg(any(target_os = "macos", test))]
fn canonical(data_dir: &Path) -> PathBuf {
    let absolute = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    for ancestor in absolute.ancestors() {
        let Ok(real) = fs::canonicalize(ancestor) else {
            continue;
        };
        return match absolute.strip_prefix(ancestor) {
            Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
            _ => real,
        };
    }
    absolute
}

pub(super) fn read_private(path: &Path) -> Result<Option<Vec<u8>>, Fault> {
    let failed = |e: std::io::Error| Fault::Other(format!("read {}: {e}", path.display()));
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed(e)),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(Fault::Exposed(path.to_path_buf()));
        }
    }
    fs::read(path).map(Some).map_err(failed)
}

fn read_key(path: &Path) -> Result<Option<Key>, Fault> {
    let Some(bytes) = read_private(path)? else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(decode_key)
        .map(Some)
        .ok_or_else(|| Fault::KeyDamaged(path.to_path_buf()))
}
