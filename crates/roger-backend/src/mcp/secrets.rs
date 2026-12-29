//! Encrypted storage for MCP keys and sign-ins.
//!
//! Values live in `mcp_secrets.json`, each sealed with a key kept in the macOS Keychain. The
//! values themselves are not Keychain items: `security` takes them through a line-based stdin
//! that fails past ~4 KB and echoes the overflow in its error, and sign-in tokens can be longer.

use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const KEY_LEN: usize = 32;
const LOCKED_OUT: &str = "Roger can't unlock its saved MCP keys. Sign in again.";

#[derive(Clone)]
pub struct SecretStore {
    data_dir: PathBuf,
    /// Serializes read-modify-write of the file, and holds the key once read.
    key: Arc<Mutex<Option<[u8; KEY_LEN]>>>,
}

impl SecretStore {
    pub fn open(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            key: Arc::new(Mutex::new(None)),
        }
    }

    pub fn get(&self, name: &str) -> Result<Option<String>, String> {
        let mut key = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        let entries = self.read_entries()?;
        let Some(sealed) = entries.get(name) else {
            return Ok(None);
        };
        let key = self.existing_key(&mut key)?.ok_or(LOCKED_OUT)?;
        open(&key, name, sealed).map(Some)
    }

    /// Needs no key, so it answers without the Keychain.
    pub fn contains(&self, name: &str) -> bool {
        self.read_entries()
            .is_ok_and(|entries| entries.contains_key(name))
    }

    pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let mut cached = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        let mut entries = self.read_entries()?;
        let key = match self.existing_key(&mut cached)? {
            Some(existing) => existing,
            None => {
                let fresh = random::<KEY_LEN>()?;
                key_store::create(&self.data_dir, &B64.encode(fresh))?;
                *cached = Some(fresh);
                entries.clear();
                fresh
            }
        };
        entries.insert(name.to_string(), seal(&key, name, value)?);
        self.write_entries(&entries)
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        self.retain(|entry| entry != name)
    }

    /// Removes every secret whose name starts with `prefix`.
    pub fn remove_prefix(&self, prefix: &str) -> Result<(), String> {
        self.retain(|entry| !entry.starts_with(prefix))
    }

    pub fn export_prefix(&self, prefix: &str) -> Result<BTreeMap<String, String>, String> {
        let mut cached = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        let entries = self.read_entries()?;
        let matching: Vec<(&String, &String)> = entries
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .collect();
        if matching.is_empty() {
            return Ok(BTreeMap::new());
        }
        let key = self.existing_key(&mut cached)?.ok_or(LOCKED_OUT)?;
        let mut out = BTreeMap::new();
        for (name, sealed) in matching {
            if let Ok(plain) = open(&key, name, sealed) {
                out.insert(name.clone(), plain);
            }
        }
        Ok(out)
    }

    pub fn replace_prefix(
        &self,
        prefix: &str,
        replacements: &BTreeMap<String, String>,
    ) -> Result<usize, String> {
        let mut cached = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        let mut entries = self.read_entries()?;
        entries.retain(|k, _| !k.starts_with(prefix));
        if replacements.is_empty() {
            self.write_entries(&entries)?;
            return Ok(0);
        }
        let key = match self.existing_key(&mut cached)? {
            Some(existing) => existing,
            None => {
                let fresh = random::<KEY_LEN>()?;
                key_store::create(&self.data_dir, &B64.encode(fresh))?;
                *cached = Some(fresh);
                fresh
            }
        };
        let mut count = 0usize;
        for (name, value) in replacements {
            if !name.starts_with(prefix) {
                continue;
            }
            entries.insert(name.clone(), seal(&key, name, value)?);
            count += 1;
        }
        self.write_entries(&entries)?;
        Ok(count)
    }

    fn retain(&self, keep: impl Fn(&str) -> bool) -> Result<(), String> {
        let _lock = self.key.lock().map_err(|_| "Secret store lock poisoned")?;
        let mut entries = self.read_entries()?;
        let before = entries.len();
        entries.retain(|name, _| keep(name));
        if entries.len() == before {
            return Ok(());
        }
        self.write_entries(&entries)
    }

    fn existing_key(
        &self,
        cached: &mut Option<[u8; KEY_LEN]>,
    ) -> Result<Option<[u8; KEY_LEN]>, String> {
        if cached.is_some() {
            return Ok(*cached);
        }
        let Some(encoded) = key_store::load(&self.data_dir)? else {
            return Ok(None);
        };
        let key: [u8; KEY_LEN] = B64
            .decode(encoded.trim())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(LOCKED_OUT)?;
        *cached = Some(key);
        Ok(*cached)
    }

    fn file(&self) -> PathBuf {
        self.data_dir.join("mcp_secrets.json")
    }

    fn read_entries(&self) -> Result<BTreeMap<String, String>, String> {
        let path = self.file();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(e) => return Err(format!("read {}: {e}", path.display())),
        };
        serde_json::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
    }

    fn write_entries(&self, entries: &BTreeMap<String, String>) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(entries).map_err(|e| e.to_string())?;
        write_private(&self.file(), &json)
    }
}

/// Atomically replaces `path` with a file only the user can read.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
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

fn cipher(key: &[u8; KEY_LEN]) -> Result<LessSafeKey, String> {
    UnboundKey::new(&AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| "Invalid encryption key".into())
}

fn seal(key: &[u8; KEY_LEN], name: &str, value: &str) -> Result<String, String> {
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

fn open(key: &[u8; KEY_LEN], name: &str, sealed: &str) -> Result<String, String> {
    let mut bytes = B64.decode(sealed).map_err(|_| LOCKED_OUT)?;
    if bytes.len() < NONCE_LEN {
        return Err(LOCKED_OUT.into());
    }
    let mut data = bytes.split_off(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(&bytes).map_err(|_| LOCKED_OUT)?;
    let plain = cipher(key)?
        .open_in_place(nonce, Aad::from(name.as_bytes()), &mut data)
        .map_err(|_| LOCKED_OUT)?;
    String::from_utf8(plain.to_vec()).map_err(|_| LOCKED_OUT.into())
}

/// The line `security -i` reads, so the key is never a process argument.
#[cfg(target_os = "macos")]
fn keychain_add_command(service: &str, account: &str, key: &str) -> Result<String, String> {
    if account.contains(['"', '\\', '\n', '\r']) {
        return Err("Roger can't save MCP keys for a data folder whose path has quotes, backslashes or line breaks".into());
    }
    Ok(format!(
        "add-generic-password -s \"{service}\" -a \"{account}\" -w \"{key}\"\n"
    ))
}

#[cfg(target_os = "macos")]
mod system_key {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    const SECURITY: &str = "/usr/bin/security";
    const SERVICE: &str = "Roger MCP secrets";
    /// `errSecItemNotFound`; any other failure may be a locked Keychain holding a good key.
    const NOT_FOUND: i32 = 44;

    /// Each data folder has its own key, so development and test data never share one.
    fn account(data_dir: &Path) -> String {
        std::fs::canonicalize(data_dir)
            .unwrap_or_else(|_| data_dir.to_path_buf())
            .to_string_lossy()
            .into_owned()
    }

    pub fn load(data_dir: &Path) -> Result<Option<String>, String> {
        let out = Command::new(SECURITY)
            .args(["find-generic-password", "-s", SERVICE, "-a"])
            .arg(account(data_dir))
            .arg("-w")
            .output()
            .map_err(|e| format!("run security: {e}"))?;
        if out.status.success() {
            return Ok(Some(
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            ));
        }
        match out.status.code() {
            Some(NOT_FOUND) => Ok(None),
            code => Err(format!(
                "Roger couldn't read its key from the Keychain (security exited with {code:?}). Unlock the Keychain and try again."
            )),
        }
    }

    /// Never replaces an item: a key that exists but couldn't be read stays as it is.
    pub fn create(data_dir: &Path, key: &str) -> Result<(), String> {
        let line = super::keychain_add_command(SERVICE, &account(data_dir), key)?;
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("run security: {e}"))?;
        child
            .stdin
            .take()
            .ok_or("security stdin unavailable")?
            .write_all(line.as_bytes())
            .map_err(|e| format!("write to security: {e}"))?;
        child.wait().map_err(|e| format!("run security: {e}"))?;
        // `security -i` can exit 0 after a failed command, so read the key back.
        if load(data_dir)?.as_deref() != Some(key) {
            return Err("Roger couldn't save its key to the Keychain".into());
        }
        Ok(())
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn resolve_linux_key_path(xdg_config_home: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(xdg).join("roger").join("mcp_secrets.key"));
    }
    home.map(|h| h.join(".config").join("roger").join("mcp_secrets.key"))
}

fn create_file_key(key_path: &Path, key: &str) -> Result<(), String> {
    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("write {}: {e}", key_path.display()))?;
    }
    create_private(key_path, key.as_bytes())
        .map_err(|e| format!("write {}: {e}", key_path.display()))
}

fn load_file_key_with_migration(key_path: &Path, legacy_path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(key_path) {
        Ok(key) => Ok(Some(key)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if legacy_path == key_path {
                return Ok(None);
            }
            let legacy_key = match std::fs::read_to_string(legacy_path) {
                Ok(key) => key,
                Err(le) if le.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(le) => return Err(format!("read {}: {le}", legacy_path.display())),
            };
            if let Some(parent) = key_path.parent() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    eprintln!(
                        "[mcp_secrets] failed to create {} during key migration: {err}",
                        parent.display()
                    );
                    return Ok(Some(legacy_key));
                }
            }
            match create_private(key_path, legacy_key.as_bytes()) {
                Ok(()) => {
                    let _ = std::fs::remove_file(legacy_path);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => {
                    eprintln!(
                        "[mcp_secrets] failed to migrate key to {}: {err}",
                        key_path.display()
                    );
                }
            }
            Ok(Some(legacy_key))
        }
        Err(e) => Err(format!("read {}: {e}", key_path.display())),
    }
}

#[cfg(not(target_os = "macos"))]
mod system_key {
    use std::path::{Path, PathBuf};

    fn key_path(data_dir: &Path) -> PathBuf {
        let xdg = std::env::var("XDG_CONFIG_HOME").ok();
        let home = dirs::home_dir();
        super::resolve_linux_key_path(xdg.as_deref(), home.as_deref())
            .unwrap_or_else(|| data_dir.join("mcp_secrets.key"))
    }

    pub fn load(data_dir: &Path) -> Result<Option<String>, String> {
        let target = key_path(data_dir);
        let legacy = data_dir.join("mcp_secrets.key");
        super::load_file_key_with_migration(&target, &legacy)
    }

    pub fn create(data_dir: &Path, key: &str) -> Result<(), String> {
        let target = key_path(data_dir);
        super::create_file_key(&target, key)
    }
}

static USES_SYSTEM_KEY: AtomicBool = AtomicBool::new(false);

/// why: only the real program may reach the Keychain, so it asks for it. Tests in any crate get a
/// key file in their own data folder.
pub fn use_system_key() {
    USES_SYSTEM_KEY.store(true, Ordering::Relaxed);
}

mod key_store {
    use super::{system_key, Ordering, USES_SYSTEM_KEY};
    use std::path::Path;

    pub fn load(data_dir: &Path) -> Result<Option<String>, String> {
        if USES_SYSTEM_KEY.load(Ordering::Relaxed) {
            return system_key::load(data_dir);
        }
        let path = data_dir.join("mcp_secrets.key");
        super::load_file_key_with_migration(&path, &path)
    }

    pub fn create(data_dir: &Path, key: &str) -> Result<(), String> {
        if USES_SYSTEM_KEY.load(Ordering::Relaxed) {
            return system_key::create(data_dir, key);
        }
        super::create_file_key(&data_dir.join("mcp_secrets.key"), key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_key_path_respects_xdg_config_home_and_falls_back_to_home() {
        assert_eq!(
            resolve_linux_key_path(Some("/custom/config"), Some(Path::new("/home/alice"))),
            Some(PathBuf::from("/custom/config/roger/mcp_secrets.key"))
        );
        assert_eq!(
            resolve_linux_key_path(Some("   "), Some(Path::new("/home/alice"))),
            Some(PathBuf::from("/home/alice/.config/roger/mcp_secrets.key"))
        );
        assert_eq!(
            resolve_linux_key_path(None, Some(Path::new("/home/alice"))),
            Some(PathBuf::from("/home/alice/.config/roger/mcp_secrets.key"))
        );
        assert_eq!(resolve_linux_key_path(None, None), None);
    }

    #[test]
    fn legacy_key_is_migrated_to_config_path() {
        let tmp = std::env::temp_dir().join(format!("roger-secret-mig-{}", uuid::Uuid::new_v4()));
        let legacy = tmp.join("data/mcp_secrets.key");
        let target = tmp.join("config/roger/mcp_secrets.key");
        create_file_key(&legacy, "secret-key-b64").unwrap();

        let loaded = load_file_key_with_migration(&target, &legacy).unwrap();
        assert_eq!(loaded.as_deref(), Some("secret-key-b64"));
        assert!(target.is_file());
        assert!(!legacy.exists());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret-key-b64");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
