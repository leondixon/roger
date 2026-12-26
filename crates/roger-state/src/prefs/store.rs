use super::{import_legacy_prefs, UiPrefs};
use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;

pub const PREFS_FILE: &str = "ui-prefs.json";

pub struct OpenedPrefs {
    pub prefs: UiPrefs,
    /// Shown to the user. The preferences are usable either way.
    pub notice: Option<Notice>,
}

pub enum Notice {
    Info(String),
    Error(String),
}

/// This app's saved preferences, if there are any. Nothing is copied or written.
pub fn read_prefs(data_dir: &Path) -> Result<Option<UiPrefs>> {
    let path = data_dir.join(PREFS_FILE);
    match std::fs::read(&path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map(Some)
            .with_context(|| format!("{} is damaged", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Loads this app's preferences, first copying the Electron app's when that has not been done.
/// Fails only when saved preferences exist but cannot be read, so they are never overwritten.
pub fn open_prefs(data_dir: &Path) -> Result<OpenedPrefs> {
    let mut prefs = read_prefs(data_dir)?.unwrap_or_default();
    if prefs.legacy_import.is_some() {
        return Ok(OpenedPrefs {
            prefs,
            notice: None,
        });
    }
    let imported = import_legacy_prefs(data_dir, &prefs)
        .and_then(|outcome| save_prefs(data_dir, &outcome.prefs).map(|()| outcome));
    let notice = match imported {
        Ok(outcome) => {
            prefs = outcome.prefs;
            outcome.message.map(|message| {
                if outcome.incomplete {
                    Notice::Error(message)
                } else {
                    Notice::Info(message)
                }
            })
        }
        Err(error) => Some(Notice::Error(format!(
            "Couldn't bring over your settings from the old app. Roger will try again next time it starts: {error:#}"
        ))),
    };
    Ok(OpenedPrefs { prefs, notice })
}

/// Replaces the file in one step, so a crash leaves either the old preferences or the new ones.
pub fn save_prefs(data_dir: &Path, prefs: &UiPrefs) -> Result<()> {
    let path = data_dir.join(PREFS_FILE);
    let staged = data_dir.join(format!("{PREFS_FILE}.{}.tmp", std::process::id()));
    let write = || -> Result<()> {
        let mut file = std::fs::File::create(&staged)?;
        file.write_all(&serde_json::to_vec_pretty(prefs)?)?;
        file.sync_all()?;
        std::fs::rename(&staged, &path)?;
        Ok(())
    };
    write().with_context(|| format!("saving {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_and_leave_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = UiPrefs {
            plain_view: true,
            ..Default::default()
        };
        save_prefs(dir.path(), &prefs).unwrap();
        save_prefs(dir.path(), &prefs).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [PREFS_FILE]);
        assert!(open_prefs(dir.path()).unwrap().prefs.plain_view);
    }

    #[test]
    fn damaged_preferences_are_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PREFS_FILE);
        std::fs::write(&path, "{ nope").unwrap();
        let error = open_prefs(dir.path()).err().unwrap();
        assert!(format!("{error:#}").contains("damaged"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ nope");
    }

    #[test]
    fn a_fresh_mac_has_nothing_to_bring_over() {
        let dir = tempfile::tempdir().unwrap();
        let opened = open_prefs(dir.path()).unwrap();
        assert!(opened.notice.is_none());
        assert_eq!(opened.prefs.legacy_import.unwrap().origin, None);
        assert!(dir.path().join(PREFS_FILE).exists());
    }
}
