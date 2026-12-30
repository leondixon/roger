use std::fmt;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use thiserror::Error;

const FILE_NAME: &str = "hub_token";
const TEMP_NAME: &str = "hub_token.tmp";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HubTokenError {
    #[error("Roger couldn't read the hub token in {}: {reason}", path.display())]
    Read { path: PathBuf, reason: String },
    #[error(
        "Other users of this computer can open the hub token in {}. Run: chmod 600 {}",
        path.display(),
        quoted(path)
    )]
    Exposed { path: PathBuf },
    #[error(
        "The hub token file {} is empty. Paste the hub token or pair again.",
        path.display()
    )]
    Empty { path: PathBuf },
    #[error(
        "The hub token file {} isn't text. Paste the hub token or pair again.",
        path.display()
    )]
    NotText { path: PathBuf },
    #[error("Roger couldn't save the hub token to {}: {reason}", path.display())]
    Write { path: PathBuf, reason: String },
    #[error("Roger couldn't remove the hub token in {}: {reason}", path.display())]
    Remove { path: PathBuf, reason: String },
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

pub trait HubTokenStore: Send + Sync {
    fn get(&self) -> Result<Option<String>, HubTokenError>;
    fn set(&self, token: &str) -> Result<(), HubTokenError>;
    fn clear(&self) -> Result<(), HubTokenError>;
}

#[derive(Default)]
pub struct MemoryHubTokenStore {
    token: Mutex<Option<String>>,
}

impl fmt::Debug for MemoryHubTokenStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryHubTokenStore").finish_non_exhaustive()
    }
}

impl MemoryHubTokenStore {
    fn token(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl HubTokenStore for MemoryHubTokenStore {
    fn get(&self) -> Result<Option<String>, HubTokenError> {
        Ok(self.token().clone())
    }

    fn set(&self, token: &str) -> Result<(), HubTokenError> {
        *self.token() = Some(token.to_string());
        Ok(())
    }

    fn clear(&self) -> Result<(), HubTokenError> {
        *self.token() = None;
        Ok(())
    }
}

#[derive(Debug)]
pub struct FileHubTokenStore {
    path: PathBuf,
    writes: Mutex<()>,
}

impl FileHubTokenStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE_NAME),
            writes: Mutex::new(()),
        }
    }

    fn replace(&self, token: &str) -> io::Result<()> {
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir)?;
        let temp = dir.join(TEMP_NAME);
        remove_if_present(&temp)?;
        let written = write_private(&temp, token.as_bytes())
            .and_then(|()| fs::rename(&temp, &self.path));
        if written.is_err() {
            if let Err(error) = remove_if_present(&temp) {
                tracing::warn!(%error, path = %temp.display(), "could not remove a temporary file");
            }
        }
        written?;
        File::open(dir)?.sync_all()
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    // why: a strict umask would leave the file unwritable by its owner.
    file.set_permissions(Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

impl HubTokenStore for FileHubTokenStore {
    fn get(&self) -> Result<Option<String>, HubTokenError> {
        let path = || self.path.clone();
        let failed = |error: io::Error| HubTokenError::Read {
            path: path(),
            reason: error.to_string(),
        };
        let metadata = match fs::metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        if !metadata.is_file() {
            return Err(HubTokenError::Read {
                path: path(),
                reason: "it is not a file".to_string(),
            });
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(HubTokenError::Exposed { path: path() });
        }
        let bytes = fs::read(&self.path).map_err(failed)?;
        let text =
            String::from_utf8(bytes).map_err(|_| HubTokenError::NotText { path: path() })?;
        match text.trim() {
            "" => Err(HubTokenError::Empty { path: path() }),
            token => Ok(Some(token.to_string())),
        }
    }

    fn set(&self, token: &str) -> Result<(), HubTokenError> {
        let failed = |reason: String| HubTokenError::Write {
            path: self.path.clone(),
            reason,
        };
        let token = token.trim();
        if token.is_empty() {
            return Err(failed("the token is empty".to_string()));
        }
        let _writing = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        self.replace(token)
            .map_err(|error| failed(error.to_string()))
    }

    fn clear(&self) -> Result<(), HubTokenError> {
        let _writing = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        remove_if_present(&self.path).map_err(|error| HubTokenError::Remove {
            path: self.path.clone(),
            reason: error.to_string(),
        })
    }
}

/// why: headless and demo runs must not read or replace the token of the real app.
pub fn hub_token_store(data_dir: Option<&Path>, headless: bool) -> Arc<dyn HubTokenStore> {
    match data_dir {
        Some(dir) if !headless => Arc::new(FileHubTokenStore::new(dir)),
        _ => Arc::new(MemoryHubTokenStore::default()),
    }
}
