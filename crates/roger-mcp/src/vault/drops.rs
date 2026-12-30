use crate::vault::validate_vault_key;
use roger_runtime::acp_transport::validate_runtime_env_name;
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DROP_ROOT_DIR: &str = "vault-drops";
pub const KEY_FILE_ENV_PREFIX: &str = "ROGER_KEY_FILE_";
pub const KEYS_DONE_ENV: &str = "ROGER_KEYS_DONE";
pub const HANDOVER_DROP_PREFIX: &str = "handover_";
const MAX_DROP_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreparedDrop {
    pub drop_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InspectedDrop {
    pub drop_id: String,
    pub key: String,
    pub byte_len: usize,
    pub sha256_prefix: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DropContents {
    pub drop_id: String,
    pub key: String,
    pub value: String,
    pub byte_len: usize,
    pub sha256_prefix: String,
}

impl std::fmt::Debug for DropContents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DropContents")
            .field("drop_id", &self.drop_id)
            .field("key", &self.key)
            .field("value", &"[REDACTED]")
            .field("byte_len", &self.byte_len)
            .field("sha256_prefix", &self.sha256_prefix)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct DropFileStore {
    root: PathBuf,
}

impl DropFileStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join(DROP_ROOT_DIR),
        }
    }

    pub fn prepare_drop(
        &self,
        task_id: &str,
        drop_id: Option<&str>,
    ) -> Result<PreparedDrop, String> {
        let safe_task = sanitize_segment(task_id, "task_id")?;
        let id = match drop_id {
            Some(existing) => sanitize_segment(existing, "drop_id")?,
            None => format!("vdrop_{}", Uuid::new_v4().simple()),
        };

        ensure_private_dir(&self.root)?;
        let task_dir = self.root.join(&safe_task);
        ensure_private_dir(&task_dir)?;

        let file_path = task_dir.join(format!("{id}.drop"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts
            .open(&file_path)
            .map_err(|err| format!("Failed to create drop-file: {err}"))?;
        let _ = file.sync_all();

        Ok(PreparedDrop {
            drop_id: id,
            path: file_path.to_string_lossy().to_string(),
        })
    }

    pub fn inspect_drop(
        &self,
        task_id: &str,
        drop_id: &str,
        explicit_key: Option<&str>,
    ) -> Result<InspectedDrop, String> {
        let path = self.resolve_existing_drop_path(task_id, drop_id)?;
        let raw = read_verified_drop_file(&path)?;
        let (key, value) = parse_drop_payload(&raw, explicit_key)?;
        let byte_len = value.len();
        let sha256_prefix = sha256_hex_prefix(value.as_bytes());
        Ok(InspectedDrop {
            drop_id: drop_id.to_string(),
            key,
            byte_len,
            sha256_prefix,
        })
    }

    pub fn read_drop(
        &self,
        task_id: &str,
        drop_id: &str,
        explicit_key: Option<&str>,
    ) -> Result<DropContents, String> {
        let path = self.resolve_existing_drop_path(task_id, drop_id)?;
        let raw = read_verified_drop_file(&path)?;
        let (key, value) = parse_drop_payload(&raw, explicit_key)?;
        let byte_len = value.len();
        let sha256_prefix = sha256_hex_prefix(value.as_bytes());
        Ok(DropContents {
            drop_id: drop_id.to_string(),
            key,
            value,
            byte_len,
            sha256_prefix,
        })
    }

    pub fn shred_drop(&self, task_id: &str, drop_id: &str) -> Result<bool, String> {
        let safe_task = sanitize_segment(task_id, "task_id")?;
        let safe_drop = sanitize_segment(drop_id, "drop_id")?;
        let path = self
            .root
            .join(&safe_task)
            .join(format!("{safe_drop}.drop"));
        if !path.exists() && fs::symlink_metadata(&path).is_err() {
            return Ok(false);
        }
        shred_file(&path)?;
        Ok(true)
    }

    pub fn shred_task_drops(&self, task_id: &str) -> usize {
        let Ok(safe_task) = sanitize_segment(task_id, "task_id") else {
            return 0;
        };
        let task_dir = self.root.join(safe_task);
        shred_directory(&task_dir)
    }

    pub fn shred_leftover_handovers(&self) {
        let Ok(tasks) = fs::read_dir(&self.root) else {
            return;
        };
        for file in tasks
            .flatten()
            .filter_map(|task| fs::read_dir(task.path()).ok())
            .flat_map(|files| files.flatten())
        {
            if !file
                .file_name()
                .to_string_lossy()
                .starts_with(HANDOVER_DROP_PREFIX)
            {
                continue;
            }
            if let Err(err) = shred_file(&file.path()) {
                eprintln!("[vault-drops] could not shred a leftover hand-over: {err}");
            }
        }
    }

    pub fn sweep_orphan_drops(&self, active_task_ids: &HashSet<String>) -> usize {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return 0;
        };
        let mut shredded = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !active_task_ids.contains(&name) {
                shredded += shred_directory(&entry.path());
            }
        }
        shredded
    }

    fn resolve_existing_drop_path(&self, task_id: &str, drop_id: &str) -> Result<PathBuf, String> {
        let safe_task = sanitize_segment(task_id, "task_id")?;
        let safe_drop = sanitize_segment(drop_id, "drop_id")?;
        let task_dir = self.root.join(&safe_task);
        let path = task_dir.join(format!("{safe_drop}.drop"));
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| format!("Drop-file '{safe_drop}' not found for task '{safe_task}'"))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err("Drop-file must be a regular file (symlinks are rejected)".to_string());
        }
        let canonical_dir = fs::canonicalize(&task_dir)
            .map_err(|err| format!("Failed to resolve drop directory: {err}"))?;
        let canonical_file = fs::canonicalize(&path)
            .map_err(|err| format!("Failed to resolve drop-file: {err}"))?;
        if canonical_file.parent() != Some(canonical_dir.as_path()) {
            return Err("Drop-file escapes its task directory".to_string());
        }
        Ok(path)
    }
}

fn sanitize_segment(raw: &str, field: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!("Invalid {field}"));
    }
    Ok(trimmed.to_string())
}

fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|err| format!("Failed to create drop directory: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|err| format!("Failed to restrict drop directory permissions: {err}"))?;
    }
    Ok(())
}

fn read_verified_drop_file(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| format!("Failed to inspect drop-file metadata: {err}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("Drop-file must be a regular file".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!(
                "Drop-file has overly permissive mode {mode:04o}; expected 0600"
            ));
        }
    }
    if meta.len() > MAX_DROP_BYTES {
        return Err(format!(
            "Drop-file exceeds maximum size of {MAX_DROP_BYTES} bytes"
        ));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts
        .open(path)
        .map_err(|err| format!("Failed to open drop-file: {err}"))?;
    let mut buf = Vec::new();
    file.take(MAX_DROP_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|err| format!("Failed to read drop-file: {err}"))?;
    if buf.len() as u64 > MAX_DROP_BYTES {
        return Err(format!(
            "Drop-file exceeds maximum size of {MAX_DROP_BYTES} bytes"
        ));
    }
    String::from_utf8(buf).map_err(|_| "Drop-file must contain valid UTF-8".to_string())
}

pub fn parse_drop_payload(
    raw: &str,
    explicit_key: Option<&str>,
) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Drop-file is empty".to_string());
    }
    let target = explicit_key.map(validate_runtime_env_name).transpose()?;
    let named = named_payload(trimmed, target.as_deref());
    let (key, value) = match (named, target) {
        (Some((name, value)), None) => (validate_vault_key(&name)?, value),
        (Some((name, value)), Some(target)) if name == target => (target, value),
        // why: a raw base64 value can look like `NAME=`, so any other name means the text is the value.
        (_, Some(target)) => (target, trimmed.to_string()),
        (None, None) => {
            return Err(
                "Could not parse drop-file: expected KEY=value, JSON object, or pass `key` for raw value mode"
                    .to_string(),
            )
        }
    };
    if value.is_empty() {
        return Err("Drop-file secret value is empty".to_string());
    }
    Ok((key, value))
}

fn named_payload(trimmed: &str, target: Option<&str>) -> Option<(String, String)> {
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
            if let (Some(Value::String(k)), Some(Value::String(v))) =
                (map.get("key"), map.get("value"))
            {
                return Some((k.trim().to_string(), v.clone()));
            }
            if let Some((name, Value::String(v))) =
                target.and_then(|name| Some((name, map.get(name)?)))
            {
                return Some((name.to_string(), v.clone()));
            }
            if map.len() == 1 {
                if let Some((k, Value::String(v))) = map.iter().next() {
                    return Some((k.trim().to_string(), v.clone()));
                }
            }
        }
    }

    let mut lines = trimmed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return None;
    };
    let (name, value) = line
        .strip_prefix("export ")
        .unwrap_or(line)
        .trim()
        .split_once('=')?;
    let name = name.trim();
    (target == Some(name) || validate_vault_key(name).is_ok())
        .then(|| (name.to_string(), unquote_dotenv_value(value.trim())))
}

fn unquote_dotenv_value(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        return raw[1..raw.len() - 1].to_string();
    }
    raw.to_string()
}

fn sha256_hex_prefix(bytes: &[u8]) -> String {
    let hash = digest(&SHA256, bytes);
    let mut out = String::with_capacity(8);
    for b in &hash.as_ref()[..4] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn shred_file(path: &Path) -> Result<(), String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("Failed to stat drop-file for shredding: {err}")),
    };
    if meta.file_type().is_file() {
        let len = meta.len() as usize;
        if len > 0 {
            if let Ok(mut file) = OpenOptions::new().write(true).open(path) {
                let zeros = vec![0u8; len.min(MAX_DROP_BYTES as usize)];
                let _ = file.seek(SeekFrom::Start(0));
                let _ = file.write_all(&zeros);
                let _ = file.sync_all();
            }
        }
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("Failed to delete drop-file: {err}")),
    }
}

fn shred_directory(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        let _ = fs::remove_dir(dir);
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            count += shred_directory(&path);
        } else if shred_file(&path).is_ok() {
            count += 1;
        }
    }
    let _ = fs::remove_dir(dir);
    count
}
