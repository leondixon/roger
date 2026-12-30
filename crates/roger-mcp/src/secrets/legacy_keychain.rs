use super::key_file::KeyPlace;
use super::{decode_key, opens_any, write_private, Entries, Fault, Key};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) trait OldKeychain: Send + Sync {
    fn read(&self, data_dir: &Path) -> Result<Option<String>, String>;
    fn delete(&self, data_dir: &Path) -> Result<(), String>;
}

#[cfg(target_os = "macos")]
pub(super) struct MacKeychain;

#[cfg(target_os = "macos")]
mod security {
    use std::path::Path;
    use std::process::{Command, Output};

    const SECURITY: &str = "/usr/bin/security";
    const SERVICE: &str = "Roger MCP secrets";
    /// `errSecItemNotFound`; any other failure may be a locked Keychain holding a good key.
    const NOT_FOUND: i32 = 44;

    fn run(action: &str, data_dir: &Path, extra: &[&str]) -> Result<Option<Output>, String> {
        let account = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        let out = Command::new(SECURITY)
            .args([action, "-s", SERVICE, "-a"])
            .arg(account.to_string_lossy().as_ref())
            .args(extra)
            .output()
            .map_err(|e| format!("run security: {e}"))?;
        if out.status.success() {
            return Ok(Some(out));
        }
        match out.status.code() {
            Some(NOT_FOUND) => Ok(None),
            code => Err(format!("security exited with {code:?}")),
        }
    }

    impl super::OldKeychain for super::MacKeychain {
        fn read(&self, data_dir: &Path) -> Result<Option<String>, String> {
            Ok(run("find-generic-password", data_dir, &["-w"])?
                .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string()))
        }

        fn delete(&self, data_dir: &Path) -> Result<(), String> {
            run("delete-generic-password", data_dir, &[]).map(|_| ())
        }
    }
}

pub(super) fn import(place: &KeyPlace, data_dir: &Path, entries: &Entries) -> Result<Key, Fault> {
    let missing = || Fault::KeyMissing(place.path.clone());
    let Some(keychain) = &place.keychain else {
        return Err(missing());
    };
    let Some(encoded) = keychain
        .read(data_dir)
        .map_err(Fault::KeychainUnavailable)?
    else {
        return place.load()?.ok_or_else(missing);
    };
    let key = decode_key(&encoded)
        .filter(|key| opens_any(key, entries))
        .ok_or_else(|| Fault::KeychainKeyWrong(place.path.clone()))?;
    place.make_folder()?;
    write_private(&marker(place), fingerprint(&key).as_bytes())?;
    let published = place.publish(&key)?;
    if !opens_any(&published, entries) {
        return Err(Fault::WrongKey(place.path.clone()));
    }
    finish_import(place, data_dir, &published);
    Ok(published)
}

/// why: the marker survives a run that stopped between writing the key file and deleting the old
/// item, and names the key so that no other item is ever deleted.
pub(super) fn finish_import(place: &KeyPlace, data_dir: &Path, key: &Key) {
    let Some(keychain) = &place.keychain else {
        return;
    };
    let marker = marker(place);
    if !fs::read_to_string(&marker).is_ok_and(|noted| noted == fingerprint(key)) {
        return;
    }
    let finished = keychain
        .delete(data_dir)
        .and_then(|()| fs::remove_file(&marker).map_err(|e| e.to_string()));
    if let Err(e) = finished {
        eprintln!("[mcp_secrets] the old Keychain item is still there, will retry: {e}");
    }
}

fn marker(place: &KeyPlace) -> PathBuf {
    place.path.with_extension("keychain-import")
}

fn fingerprint(key: &Key) -> String {
    ring::digest::digest(&ring::digest::SHA256, key)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
