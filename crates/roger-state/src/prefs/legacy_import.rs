//! Copies the Electron app's preferences out of Chromium's localStorage, a LevelDB database under
//! `Local Storage/leveldb`. The original is only ever read, through a temporary copy, because the
//! old app may be running and holding its lock.

use super::{LegacyImport, UiPrefs};
use crate::approvals::{upsert_approval_rule, ApprovalRule, ApprovalScope};
use crate::logic::integrations::shortcuts::sanitize_shortcuts;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::Value;
use std::path::Path;

const PACKAGED_ORIGIN: &str = "file://";
const DEV_ORIGIN: &str = "http://127.0.0.1:4000";
const COPY_ATTEMPTS: usize = 3;

const APPROVALS: &str = "savedApprovals";
const SHORTCUTS: &str = "shortcuts.v1";
const PLAIN_VIEW: &str = "plainView";
const CANVAS_VIEW: &str = "repoNetworkViewMode";
const ORBIT_STYLE: &str = "orbitStyle";
const COLLAPSED_SECTIONS: &str = "orchestrator.collapsedThreadSections";
const ACKNOWLEDGED: &str = "orchestrator.acknowledgedTaskIds";
const DISMISSED_ENDED: &str = "orchestrator.dismissedEndedTasks";
const REPLY_CARDS: &str = "orchestrator.replyCards.v1";
const ANNOUNCED_RESUME: &str = "orchestrator.lastAnnouncedResume";
const SLACK_PANE: &str = "slackPanel";
const LINEAR_PANE: &str = "linearPane";
const SETUP_SEEN: &str = "setup.seen";

pub struct ImportOutcome {
    pub prefs: UiPrefs,
    pub message: Option<String>,
    /// Something was damaged and left behind.
    pub incomplete: bool,
}

pub fn import_legacy_prefs(data_dir: &Path, native: &UiPrefs) -> Result<ImportOutcome> {
    let source = data_dir.join("Local Storage").join("leveldb");
    if !source
        .try_exists()
        .with_context(|| format!("looking for {}", source.display()))?
    {
        return Ok(finish(native.clone(), LegacyImport::default()));
    }
    let staged = tempfile::tempdir().context("making a temporary folder")?;
    copy_database(&source, staged.path())?;
    verify_logs(staged.path())?;
    let mut storage = LocalStorage::open(staged.path())?;
    let Some(origin) = storage.latest_origin()? else {
        return Ok(finish(native.clone(), LegacyImport::default()));
    };
    let mut prefs = native.clone();
    let mut report = LegacyImport {
        origin: Some(origin.to_string()),
        ..Default::default()
    };
    let mut reader = Reader {
        storage: &mut storage,
        origin,
        skipped: &mut report.skipped,
    };

    report.rules = import_rules(&mut reader, &mut prefs)?;
    import_view(&mut reader, &mut prefs)?;
    Ok(finish(prefs, report))
}

fn finish(mut prefs: UiPrefs, report: LegacyImport) -> ImportOutcome {
    let count = |n: usize| format!("{n} saved approval{}", if n == 1 { "" } else { "s" });
    let mut message = match report.rules {
        0 => String::new(),
        n => format!("Brought over {} from the old app", count(n)),
    };
    if !report.skipped.is_empty() {
        if !message.is_empty() {
            message.push_str(". ");
        }
        message.push_str(&format!(
            "Some settings from the old app were damaged and left out: {}",
            report.skipped.join("; ")
        ));
    }
    let incomplete = !report.skipped.is_empty();
    prefs.legacy_import = Some(report);
    prefs.revoked_before_import.clear();
    ImportOutcome {
        prefs,
        message: (!message.is_empty()).then_some(message),
        incomplete,
    }
}

fn import_rules(reader: &mut Reader, prefs: &mut UiPrefs) -> Result<usize> {
    let Some(groups) = reader.json(APPROVALS, "saved approvals")? else {
        return Ok(0);
    };
    let Value::Object(groups) = groups else {
        reader.skip("saved approvals are not grouped by project");
        return Ok(0);
    };
    let mut imported: Vec<ApprovalRule> = Vec::new();
    for (project_id, rules) in groups {
        let Value::Array(rules) = rules else {
            reader.skip(format!("the saved approvals of project {project_id}"));
            continue;
        };
        for raw in rules {
            let label = raw["label"].as_str().unwrap_or("unnamed").to_string();
            // why: a rule filed under another project, or with a wider scope, could answer
            // requests nobody approved.
            match serde_json::from_value::<ApprovalRule>(raw) {
                Ok(rule)
                    if !rule.project_id.is_empty()
                        && rule.project_id == project_id
                        && rule.scope == ApprovalScope::Always =>
                {
                    // why: the old app answered with the first of two rules for one action.
                    if !imported
                        .iter()
                        .any(|known| known.covers(&rule.project_id, &rule.tool_key))
                    {
                        imported.push(rule);
                    }
                }
                _ => reader.skip(format!("the saved approval “{label}”")),
            }
        }
    }
    imported.retain(|rule| {
        let revoked = prefs.revoked_before_import.iter().any(|revoked| {
            revoked.project_id == rule.project_id
                && revoked
                    .tool_key
                    .as_ref()
                    .is_none_or(|key| *key == rule.tool_key)
        });
        let known = prefs
            .approvals
            .iter()
            .any(|known| known.covers(&rule.project_id, &rule.tool_key));
        !revoked && !known
    });
    let count = imported.len();
    for rule in imported {
        upsert_approval_rule(&mut prefs.approvals, rule);
    }
    Ok(count)
}

fn import_view(reader: &mut Reader, prefs: &mut UiPrefs) -> Result<()> {
    if prefs.shortcuts.is_empty() {
        if let Some(mut saved) = reader.json(SHORTCUTS, "shortcuts")? {
            let bindings = match saved.get_mut("bindings") {
                Some(bindings) => bindings.take(),
                None => saved,
            };
            prefs.shortcuts = sanitize_shortcuts(&bindings);
            if bindings.as_array().map(Vec::len) != Some(prefs.shortcuts.len()) {
                reader.skip("shortcuts Roger can't read");
            }
        }
    }
    prefs.plain_view |= reader.text(PLAIN_VIEW)?.as_deref() == Some("true");
    prefs.setup_seen |= reader.text(SETUP_SEEN)?.is_some();
    for (saved, key) in [
        (&mut prefs.canvas_view, CANVAS_VIEW),
        (&mut prefs.orbit_style, ORBIT_STYLE),
        (&mut prefs.last_announced_resume, ANNOUNCED_RESUME),
    ] {
        if saved.is_none() {
            *saved = reader.text(key)?;
        }
    }
    if prefs.collapsed_thread_sections.is_empty() {
        prefs.collapsed_thread_sections = reader.typed(COLLAPSED_SECTIONS, "collapsed sections")?;
    }
    if prefs.acknowledged_task_ids.is_empty() {
        prefs.acknowledged_task_ids = reader.typed(ACKNOWLEDGED, "threads you had closed")?;
    }
    if prefs.dismissed_ended_tasks.is_empty() {
        prefs.dismissed_ended_tasks = reader.typed(DISMISSED_ENDED, "threads you had hidden")?;
    }
    if prefs.reply_cards.is_none() {
        prefs.reply_cards = reader.json(REPLY_CARDS, "reply cards")?;
    }
    if let Some(slack) = reader.json(SLACK_PANE, "the Slack panel")? {
        prefs.slack_pane_collapsed |= slack["paneCollapsed"] == Value::Bool(true);
    }
    if prefs.linear_pane == Default::default() {
        prefs.linear_pane = reader.typed(LINEAR_PANE, "the Linear panel")?;
    }
    Ok(())
}

struct Reader<'a> {
    storage: &'a mut LocalStorage,
    origin: &'static str,
    skipped: &'a mut Vec<String>,
}

impl Reader<'_> {
    fn skip(&mut self, what: impl Into<String>) {
        self.skipped.push(what.into());
    }

    fn text(&mut self, key: &str) -> Result<Option<String>> {
        // why: the app was once called Clankers, and renamed a key only when it next started.
        for prefix in ["roger", "clankers"] {
            if let Some(value) = self.storage.item(self.origin, &format!("{prefix}.{key}"))? {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    fn json(&mut self, key: &str, what: &str) -> Result<Option<Value>> {
        let Some(text) = self.text(key)? else {
            return Ok(None);
        };
        match serde_json::from_str(&text) {
            Ok(value) => Ok(Some(value).filter(|value: &Value| !value.is_null())),
            Err(_) => {
                self.skip(what);
                Ok(None)
            }
        }
    }

    fn typed<T: serde::de::DeserializeOwned + Default>(
        &mut self,
        key: &str,
        what: &str,
    ) -> Result<T> {
        let Some(value) = self.json(key, what)? else {
            return Ok(T::default());
        };
        Ok(serde_json::from_value(value).unwrap_or_else(|_| {
            self.skip(what);
            T::default()
        }))
    }
}

fn copy_database(source: &Path, target: &Path) -> Result<()> {
    // why: a running app can replace files while they are being copied. Only a set that looks the
    // same before and after belongs together.
    for _ in 0..COPY_ATTEMPTS {
        let before = database_files(source)?;
        let mut copied = true;
        for (name, _) in &before {
            match std::fs::copy(source.join(name), target.join(name)) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => copied = false,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("copying {}", source.join(name).display()));
                }
            }
        }
        if copied && database_files(source)? == before {
            return Ok(());
        }
        for (name, _) in database_files(target)? {
            std::fs::remove_file(target.join(name))?;
        }
    }
    bail!("the old app kept changing its settings while they were being copied")
}

/// Each file with its size, or no size for logs, which grow while the app runs.
fn database_files(dir: &Path) -> Result<Vec<(String, Option<u64>)>> {
    let mut files = Vec::new();
    let entries = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_log = name.ends_with(".log");
        if is_log
            || name.ends_with(".ldb")
            || name.ends_with(".sst")
            || name == "CURRENT"
            || name.starts_with("MANIFEST-")
        {
            files.push((name, (!is_log).then_some(entry.metadata()?.len())));
        }
    }
    files.sort();
    Ok(files)
}

/// Fails on a damaged log.
// why: the database library stops at the first bad record without saying so. Everything after it
// would be missing, including the removal of a rule.
fn verify_logs(dir: &Path) -> Result<()> {
    const BLOCK: usize = 32 * 1024;
    const HEADER: usize = 7;
    for (name, _) in database_files(dir)? {
        if !name.ends_with(".log") && !name.starts_with("MANIFEST-") {
            continue;
        }
        let bytes = std::fs::read(dir.join(&name))?;
        let mut at = 0;
        while at < bytes.len() {
            let left_in_block = BLOCK - at % BLOCK;
            if left_in_block < HEADER {
                at += left_in_block;
                continue;
            }
            // why: a record cut off by the end of the file was still being written, and was never
            // part of the database.
            let Some(header) = bytes.get(at..at + HEADER) else {
                break;
            };
            let expected = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
            let length = usize::from(u16::from_le_bytes([header[4], header[5]]));
            ensure!(
                HEADER + length <= left_in_block,
                "the old app's settings file {name} is damaged"
            );
            let Some(record) = bytes.get(at + HEADER - 1..at + HEADER + length) else {
                break;
            };
            let padding = expected == 0 && length == 0 && header[6] == 0;
            let checksum = crc32c::crc32c(record)
                .rotate_right(15)
                .wrapping_add(0xa282_ead8);
            ensure!(
                padding || checksum == expected,
                "the old app's settings file {name} is damaged"
            );
            at += HEADER + length;
        }
    }
    Ok(())
}

struct LocalStorage {
    db: rusty_leveldb::DB,
}

impl LocalStorage {
    fn open(dir: &Path) -> Result<Self> {
        ensure!(
            dir.join("CURRENT").exists(),
            "the old app's settings database is incomplete"
        );
        let options = rusty_leveldb::Options {
            create_if_missing: false,
            ..Default::default()
        };
        let db = guarded(|| rusty_leveldb::DB::open(dir, options))?
            .map_err(|error| anyhow!("opening the old app's settings: {error}"))?;
        Ok(Self { db })
    }

    fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let db = &mut self.db;
        guarded(move || {
            let snapshot = db.get_snapshot();
            db.get_at(&snapshot, key)
        })?
        .map(|value| value.map(|bytes| bytes.to_vec()))
        .map_err(|error| anyhow!("reading the old app's settings: {error}"))
    }

    fn item(&mut self, origin: &str, key: &str) -> Result<Option<String>> {
        let mut raw = format!("_{origin}\0").into_bytes();
        raw.push(LATIN_1);
        raw.extend_from_slice(key.as_bytes());
        self.get(&raw)?
            .map(|value| {
                decode_text(&value).with_context(|| format!("reading the old app's {key}"))
            })
            .transpose()
    }

    /// The installed app and a development copy kept separate preferences in one database.
    // why: only the copy used last counts. Adding the other's would bring back rules its owner
    // had already revoked.
    fn latest_origin(&mut self) -> Result<Option<&'static str>> {
        let mut latest: Option<(u64, &'static str)> = None;
        for origin in [PACKAGED_ORIGIN, DEV_ORIGIN] {
            let Some(meta) = self.get(format!("META:{origin}").as_bytes())? else {
                continue;
            };
            let modified = last_modified(&meta)
                .context("the old app's settings don't say when they were last changed")?;
            if latest.is_none_or(|(newest, _)| modified > newest) {
                latest = Some((modified, origin));
            }
        }
        Ok(latest.map(|(_, origin)| origin))
    }
}

// why: the library panics on some damaged tables. That must read as a failed import, not end the
// app.
fn guarded<T>(work: impl FnOnce() -> T) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .map_err(|_| anyhow!("the old app's settings database is damaged"))
}

const UTF_16: u8 = 0;
const LATIN_1: u8 = 1;

/// Chromium stores a string as one encoding byte and then its characters.
fn decode_text(raw: &[u8]) -> Result<String> {
    match raw.split_first() {
        Some((&LATIN_1, text)) => Ok(text.iter().map(|byte| char::from(*byte)).collect()),
        Some((&UTF_16, text)) => {
            ensure!(text.len() % 2 == 0, "half a character at the end");
            let units: Vec<u16> = text
                .as_chunks()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            Ok(String::from_utf16(&units)?)
        }
        Some((other, _)) => bail!("unknown text encoding {other}"),
        None => bail!("no text encoding"),
    }
}

/// Field 1 of Chromium's `LocalStorageOriginMetaData` message.
fn last_modified(meta: &[u8]) -> Option<u64> {
    const VARINT_FIELD_1: u8 = 0x08;
    let (&tag, rest) = meta.split_first()?;
    if tag != VARINT_FIELD_1 {
        return None;
    }
    let mut value = 0u64;
    for (index, byte) in rest.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}
