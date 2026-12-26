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
#[cfg(any(target_os = "macos", test))]
fn keychain_add_command(service: &str, account: &str, key: &str) -> Result<String, String> {
    if account.contains(['"', '\\', '\n', '\r']) {
        return Err("Roger can't save MCP keys for a data folder whose path has quotes, backslashes or line breaks".into());
    }
    Ok(format!(
        "add-generic-password -s \"{service}\" -a \"{account}\" -w \"{key}\"\n"
    ))
}

#[cfg(all(target_os = "macos", not(test)))]
mod key_store {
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
mod key_store {
    use std::path::Path;

    pub fn load(data_dir: &Path) -> Result<Option<String>, String> {
        match std::fs::read_to_string(data_dir.join("mcp_secrets.key")) {
            Ok(key) => Ok(Some(key)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("read mcp_secrets.key: {e}")),
        }
    }

    pub fn create(data_dir: &Path, key: &str) -> Result<(), String> {
        std::fs::create_dir_all(data_dir)
            .and_then(|()| super::create_private(&data_dir.join("mcp_secrets.key"), key.as_bytes()))
            .map_err(|e| format!("write mcp_secrets.key: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-secrets-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roundtrips_large_values_into_a_private_file_without_plaintext() {
        let dir = temp_dir();
        let store = SecretStore::open(&dir);
        assert_eq!(store.get("mcp/a/header/X").unwrap(), None);
        assert!(
            !dir.join("mcp_secrets.key").exists(),
            "reading creates no key"
        );

        let large = "t0k3n-".repeat(2048);
        store.set("mcp/a/header/X", &large).unwrap();
        store.set("mcp/a/oauth", "short-secret").unwrap();
        store.set("mcp/ab/oauth", "other").unwrap();

        let reopened = SecretStore::open(&dir);
        assert_eq!(reopened.get("mcp/a/header/X").unwrap(), Some(large));
        let file = fs::read_to_string(dir.join("mcp_secrets.json")).unwrap();
        assert!(!file.contains("t0k3n") && !file.contains("short-secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in ["mcp_secrets.json", "mcp_secrets.key"] {
                let mode = fs::metadata(dir.join(name)).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{name}");
            }
        }

        reopened.remove_prefix("mcp/a/").unwrap();
        assert_eq!(reopened.get("mcp/a/oauth").unwrap(), None);
        assert_eq!(
            reopened.get("mcp/ab/oauth").unwrap().as_deref(),
            Some("other")
        );
        reopened.remove("mcp/ab/oauth").unwrap();
        assert_eq!(reopened.get("mcp/ab/oauth").unwrap(), None);
    }

    #[test]
    fn a_value_moved_to_another_name_does_not_decrypt() {
        let dir = temp_dir();
        let store = SecretStore::open(&dir);
        store.set("first", "value").unwrap();
        let mut entries = store.read_entries().unwrap();
        let sealed = entries.remove("first").unwrap();
        entries.insert("second".into(), sealed);
        store.write_entries(&entries).unwrap();
        assert_eq!(store.get("second"), Err(LOCKED_OUT.to_string()));
    }

    #[test]
    fn a_missing_or_wrong_key_reports_and_a_new_key_drops_old_entries() {
        let dir = temp_dir();
        SecretStore::open(&dir).set("old", "value").unwrap();
        fs::remove_file(dir.join("mcp_secrets.key")).unwrap();

        let store = SecretStore::open(&dir);
        assert_eq!(store.get("old"), Err(LOCKED_OUT.to_string()));
        assert!(!dir.join("mcp_secrets.key").exists());
        store.set("new", "fresh").unwrap();
        assert_eq!(store.get("new").unwrap().as_deref(), Some("fresh"));
        assert_eq!(store.get("old").unwrap(), None);

        fs::write(dir.join("mcp_secrets.key"), B64.encode([7u8; KEY_LEN])).unwrap();
        assert_eq!(
            SecretStore::open(&dir).get("new"),
            Err(LOCKED_OUT.to_string())
        );

        fs::write(dir.join("mcp_secrets.key"), "not a key").unwrap();
        assert!(SecretStore::open(&dir).set("new", "x").is_err());
        assert_eq!(
            fs::read_to_string(dir.join("mcp_secrets.key")).unwrap(),
            "not a key"
        );
    }

    #[test]
    fn keychain_command_quotes_the_account_and_rejects_what_it_cannot_quote() {
        let line =
            keychain_add_command("svc", "/Users/a/Library/Application Support/x", "a2V5").unwrap();
        assert_eq!(
            line,
            "add-generic-password -s \"svc\" -a \"/Users/a/Library/Application Support/x\" -w \"a2V5\"\n"
        );
        for bad in ["a\"b", "a\nb", "a\\b"] {
            assert!(keychain_add_command("svc", bad, "k").is_err());
        }
    }
}
