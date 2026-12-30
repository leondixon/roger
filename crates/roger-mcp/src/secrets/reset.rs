use super::key_file::KeyPlace;
use super::{decode_key, opens_all, Entries, Fault, Key, SecretStore};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetReport {
    pub moved: Vec<(PathBuf, PathBuf)>,
}

impl SecretStore {
    pub fn reset(&self, force: bool) -> Result<ResetReport, String> {
        self.locked(|cached| {
            let place = self.place()?;
            let (entries, file_damaged) = match self.read_entries() {
                Ok(entries) => (entries, false),
                Err(Fault::FileDamaged(_)) => (BTreeMap::new(), true),
                Err(fault) => return Err(fault),
            };
            let (key, damaged_key) = match place.load() {
                Ok(key) => (key, None),
                Err(Fault::KeyDamaged(path)) => (None, Some(path)),
                Err(fault) => return Err(fault),
            };
            let unopenable = !entries.is_empty()
                && match key {
                    Some(key) => !opens_all(&key, &entries),
                    None => {
                        damaged_key.is_some() || !self.old_item_opens(&place, &entries, force)?
                    }
                };
            if !file_damaged && !unopenable && damaged_key.is_none() {
                return Err(Fault::Other(format!(
                    "There is nothing to reset: no saved key in {} fails to open. Nothing was changed.",
                    self.data_dir.display()
                )));
            }
            let mut moved = Vec::new();
            if file_damaged || unopenable {
                moved.push(set_aside(&self.file(), "unreadable")?);
            }
            if let Some(path) = damaged_key {
                moved.push(set_aside(&path, "damaged")?);
            }
            *cached = None;
            Ok(ResetReport { moved })
        })
    }

    fn old_item_opens(
        &self,
        place: &KeyPlace,
        entries: &Entries,
        force: bool,
    ) -> Result<bool, Fault> {
        let Some(keychain) = &place.keychain else {
            return Ok(false);
        };
        match keychain.read(&self.data_dir) {
            Ok(encoded) => Ok(encoded
                .and_then(|encoded| decode_key(&encoded))
                .is_some_and(|key: Key| opens_all(&key, entries))),
            Err(_) if force => Ok(false),
            Err(detail) => Err(Fault::Other(format!(
                "{} To give those keys up instead, run the reset again with --force.",
                Fault::KeychainUnavailable(detail).message(&self.data_dir)
            ))),
        }
    }
}

fn set_aside(path: &Path, label: &str) -> Result<(PathBuf, PathBuf), Fault> {
    let failed = |e: std::io::Error| Fault::Other(format!("move {} aside: {e}", path.display()));
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut attempt = 1;
    loop {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let target = path.with_file_name(format!("{name}.{label}-{stamp}{suffix}"));
        match fs::hard_link(path, &target) {
            Ok(()) => {
                fs::remove_file(path).map_err(failed)?;
                return Ok((path.to_path_buf(), target));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
            Err(e) => return Err(failed(e)),
        }
    }
}
