mod key_file;
mod legacy_keychain;
mod reset;
#[cfg(test)]
mod tests;

use base64::Engine;
use key_file::KeyPlace;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub use reset::ResetReport;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const KEY_LEN: usize = 32;

type Key = [u8; KEY_LEN];
type Entries = BTreeMap<String, String>;

static USES_SYSTEM_KEY: AtomicBool = AtomicBool::new(false);

/// why: only the real program may keep keys outside the data folder or read the old Keychain item,
/// so it asks for it. Tests in any crate get a key file in their own data folder.
pub fn use_system_key() {
    USES_SYSTEM_KEY.store(true, Ordering::Relaxed);
}

enum Fault {
    KeychainUnavailable(String),
    KeychainKeyWrong(PathBuf),
    KeyMissing(PathBuf),
    KeyDamaged(PathBuf),
    WrongKey(PathBuf),
    Exposed(PathBuf),
    FileDamaged(String),
    Other(String),
}

impl Fault {
    fn message(&self, data_dir: &Path) -> String {
        match self {
            Self::KeychainUnavailable(detail) => format!(
                "Roger couldn't move its saved keys out of the Keychain ({detail}). Unlock the Keychain and restart Roger. Nothing was changed."
            ),
            Self::KeychainKeyWrong(path) => format!(
                "The old key in the Keychain can't open Roger's saved keys, so no key file was written at {}. {}",
                path.display(),
                start_over(data_dir)
            ),
            Self::KeyMissing(path) => format!(
                "Roger's key file is missing, so its saved keys can't be opened: {}. {}",
                path.display(),
                start_over(data_dir)
            ),
            Self::KeyDamaged(path) => format!(
                "Roger's key file is damaged: {}. {}",
                path.display(),
                start_over(data_dir)
            ),
            Self::WrongKey(path) => format!(
                "The key in {} can't open Roger's saved keys. {}",
                path.display(),
                start_over(data_dir)
            ),
            Self::Exposed(path) => format!(
                "Other users of this computer can open {}. Run `chmod 600 {}` and try again.",
                path.display(),
                shell_quoted(path)
            ),
            Self::FileDamaged(detail) => format!(
                "Roger's saved keys file is damaged: {detail}. {}",
                start_over(data_dir)
            ),
            Self::Other(message) => message.clone(),
        }
    }
}

impl From<String> for Fault {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

fn start_over(data_dir: &Path) -> String {
    let data_dir = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    format!(
        "To start over with new keys, run `roger-backend secrets reset --data-dir {}`.",
        shell_quoted(&data_dir)
    )
}

fn shell_quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

#[derive(Clone)]
pub struct SecretStore {
    data_dir: PathBuf,
    place: Option<KeyPlace>,
    /// Serializes read-modify-write of the file, and holds the key once read.
    key: Arc<Mutex<Option<Key>>>,
}

impl SecretStore {
    pub fn open(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            place: None,
            key: Arc::new(Mutex::new(None)),
        }
    }

    #[cfg(test)]
    fn open_at(data_dir: &Path, place: KeyPlace) -> Self {
        Self {
            place: Some(place),
            ..Self::open(data_dir)
        }
    }

    pub fn get(&self, name: &str) -> Result<Option<String>, String> {
        self.locked(|cached| {
            let entries = self.read_entries()?;
            let Some(sealed) = entries.get(name) else {
                return Ok(None);
            };
            let key = self.unlock(cached, &entries)?;
            match open(&key, name, sealed) {
                Some(plain) => Ok(Some(plain)),
                None => Err(self.unopenable(&key, name, &entries)?),
            }
        })
    }

    pub fn contains(&self, name: &str) -> bool {
        self.names().contains_key(name)
    }

    pub fn count_prefix(&self, prefix: &str) -> usize {
        self.names()
            .keys()
            .filter(|name| name.starts_with(prefix))
            .count()
    }

    pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.locked(|cached| {
            let mut entries = self.read_entries()?;
            let key = if entries.is_empty() {
                self.current_or_new(cached)?
            } else {
                self.proven_key(cached, &entries)?
            };
            entries.insert(name.to_string(), seal(&key, name, value)?);
            self.write_entries(&entries)
        })
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        self.retain(|entry| entry != name)
    }

    /// Removes every secret whose name starts with `prefix`.
    pub fn remove_prefix(&self, prefix: &str) -> Result<(), String> {
        self.retain(|entry| !entry.starts_with(prefix))
    }

    pub fn export_prefix(&self, prefix: &str) -> Result<BTreeMap<String, String>, String> {
        self.locked(|cached| {
            let entries = self.read_entries()?;
            if !entries.keys().any(|name| name.starts_with(prefix)) {
                return Ok(BTreeMap::new());
            }
            let key = self.proven_key(cached, &entries)?;
            let mut out = BTreeMap::new();
            for (name, sealed) in entries.iter().filter(|(k, _)| k.starts_with(prefix)) {
                match open(&key, name, sealed) {
                    Some(plain) => out.insert(name.clone(), plain),
                    None => return Err(self.unopenable(&key, name, &entries)?),
                };
            }
            Ok(out)
        })
    }

    pub fn replace_prefix(
        &self,
        prefix: &str,
        replacements: &BTreeMap<String, String>,
    ) -> Result<usize, String> {
        self.locked(|cached| {
            let mut entries = self.read_entries()?;
            let replaces_all = entries.keys().all(|name| name.starts_with(prefix));
            let additions: Vec<_> = replacements
                .iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .collect();
            let key = match (replaces_all, additions.is_empty()) {
                (true, true) => None,
                (true, false) => Some(self.current_or_new(cached)?),
                (false, _) => Some(self.proven_key(cached, &entries)?),
            };
            entries.retain(|name, _| !name.starts_with(prefix));
            if let Some(key) = key {
                for (name, value) in &additions {
                    entries.insert((*name).clone(), seal(&key, name, value)?);
                }
            }
            self.write_entries(&entries)?;
            Ok(additions.len())
        })
    }

    pub fn import_old_key(&self) -> Result<(), String> {
        self.locked(|cached| {
            let Ok(entries) = self.read_entries() else {
                return Ok(());
            };
            if entries.is_empty() {
                return Ok(());
            }
            match self.unlock(cached, &entries) {
                Err(unavailable @ Fault::KeychainUnavailable(_)) => Err(unavailable),
                _ => Ok(()),
            }
        })
    }

    pub fn forget_folder_key(&self) -> Result<(), String> {
        self.locked(|cached| {
            *cached = None;
            self.place()?.forget()
        })
    }

    fn retain(&self, keep: impl Fn(&str) -> bool) -> Result<(), String> {
        self.locked(|_| {
            let mut entries = self.read_entries()?;
            let before = entries.len();
            entries.retain(|name, _| keep(name));
            if entries.len() == before {
                return Ok(());
            }
            self.write_entries(&entries)
        })
    }

    fn locked<T>(
        &self,
        work: impl FnOnce(&mut Option<Key>) -> Result<T, Fault>,
    ) -> Result<T, String> {
        let mut cached = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        work(&mut cached).map_err(|fault| fault.message(&self.data_dir))
    }

    fn place(&self) -> Result<KeyPlace, Fault> {
        match &self.place {
            Some(place) => Ok(place.clone()),
            None if USES_SYSTEM_KEY.load(Ordering::Relaxed) => KeyPlace::system(&self.data_dir),
            None => Ok(KeyPlace::in_data_dir(&self.data_dir)),
        }
    }

    fn unlock(&self, cached: &mut Option<Key>, entries: &Entries) -> Result<Key, Fault> {
        if let Some(key) = *cached {
            return Ok(key);
        }
        let place = self.place()?;
        let key = match place.load()? {
            Some(key) => {
                legacy_keychain::finish_import(&place, &self.data_dir, &key);
                key
            }
            None => legacy_keychain::import(&place, &self.data_dir, entries)?,
        };
        *cached = Some(key);
        Ok(key)
    }

    fn proven_key(&self, cached: &mut Option<Key>, entries: &Entries) -> Result<Key, Fault> {
        let key = self.unlock(cached, entries)?;
        if opens_any(&key, entries) {
            Ok(key)
        } else {
            Err(Fault::WrongKey(self.place()?.path))
        }
    }

    fn current_or_new(&self, cached: &mut Option<Key>) -> Result<Key, Fault> {
        let place = self.place()?;
        let key = match place.load()? {
            Some(key) => {
                legacy_keychain::finish_import(&place, &self.data_dir, &key);
                key
            }
            None => place.publish(&random::<KEY_LEN>()?)?,
        };
        *cached = Some(key);
        Ok(key)
    }

    fn unopenable(&self, key: &Key, name: &str, entries: &Entries) -> Result<Fault, Fault> {
        if !opens_any(key, entries) {
            return Ok(Fault::WrongKey(self.place()?.path));
        }
        Ok(Fault::Other(format!(
            "The saved key '{name}' in {} is damaged and can't be opened. {}",
            self.file().display(),
            start_over(&self.data_dir)
        )))
    }

    fn file(&self) -> PathBuf {
        self.data_dir.join("mcp_secrets.json")
    }

    fn names(&self) -> Entries {
        fs::read(self.file())
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    fn read_entries(&self) -> Result<Entries, Fault> {
        let path = self.file();
        let Some(json) = key_file::read_private(&path)? else {
            return Ok(BTreeMap::new());
        };
        serde_json::from_slice(&json).map_err(|e| {
            Fault::FileDamaged(format!(
                "{} at line {}, column {}",
                path.display(),
                e.line(),
                e.column()
            ))
        })
    }

    fn write_entries(&self, entries: &Entries) -> Result<(), Fault> {
        let json = serde_json::to_vec_pretty(entries).map_err(|e| e.to_string())?;
        Ok(write_private(&self.file(), &json)?)
    }
}

/// Atomically replaces `path` with a file only the user can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let context = |e: std::io::Error| format!("write {}: {e}", path.display());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(context)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    let written = create_private(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.map_err(context)
}

/// Fails if `path` exists. The mode is set at creation, so the file is never readable by others.
fn create_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not generate random bytes")?;
    Ok(bytes)
}

fn cipher(key: &Key) -> Result<LessSafeKey, String> {
    UnboundKey::new(&AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| "Invalid encryption key".into())
}

fn seal(key: &Key, name: &str, value: &str) -> Result<String, String> {
    let nonce = random::<NONCE_LEN>()?;
    let mut sealed = value.as_bytes().to_vec();
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(name.as_bytes()),
            &mut sealed,
        )
        .map_err(|_| "Could not encrypt the secret")?;
    let mut out = nonce.to_vec();
    out.append(&mut sealed);
    Ok(B64.encode(out))
}

fn open(key: &Key, name: &str, sealed: &str) -> Option<String> {
    let mut bytes = B64.decode(sealed).ok()?;
    if bytes.len() < NONCE_LEN {
        return None;
    }
    let mut data = bytes.split_off(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(&bytes).ok()?;
    let plain = cipher(key)
        .ok()?
        .open_in_place(nonce, Aad::from(name.as_bytes()), &mut data)
        .ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

fn opens_any(key: &Key, entries: &Entries) -> bool {
    entries
        .iter()
        .any(|(name, sealed)| open(key, name, sealed).is_some())
}

fn opens_all(key: &Key, entries: &Entries) -> bool {
    entries
        .iter()
        .all(|(name, sealed)| open(key, name, sealed).is_some())
}

fn decode_key(encoded: &str) -> Option<Key> {
    B64.decode(encoded.trim()).ok()?.try_into().ok()
}
