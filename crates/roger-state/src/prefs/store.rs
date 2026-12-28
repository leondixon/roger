use super::UiPrefs;
use anyhow::{Context, Result};
use std::path::Path;

pub const PREFS_FILE: &str = "ui-prefs.json";

pub struct OpenedPrefs {
    pub prefs: UiPrefs,
    /// why: shown to the user; the preferences are usable either way.
    pub notice: Option<Notice>,
}

pub enum Notice {
    Info(String),
    Error(String),
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::io::Write;

    /// why: only reads: nothing is copied or written.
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

    /// why: fails only when saved preferences cannot be read, so they are never overwritten.
    pub fn open_prefs(data_dir: &Path) -> Result<OpenedPrefs> {
        let prefs = read_prefs(data_dir)?.unwrap_or_default();
        Ok(OpenedPrefs {
            prefs,
            notice: None,
        })
    }

    /// why: replaces the file in one step, so a crash leaves either the old or the new preferences.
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
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{open_prefs, read_prefs, save_prefs};

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;

    pub const STORAGE_KEY: &str = "roger.ui-prefs";

    fn storage() -> Result<web_sys::Storage> {
        web_sys::window()
            .context("no browser window")?
            .local_storage()
            .map_err(|error| anyhow::anyhow!("local storage is unavailable: {error:?}"))?
            .context("local storage is unavailable")
    }

    /// why: only reads: nothing is copied or written.
    pub fn read_prefs(_data_dir: &Path) -> Result<Option<UiPrefs>> {
        let raw = storage()?
            .get_item(STORAGE_KEY)
            .map_err(|error| anyhow::anyhow!("reading {STORAGE_KEY}: {error:?}"))?;
        raw.map(|raw| {
            serde_json::from_str(&raw).with_context(|| format!("{STORAGE_KEY} is damaged"))
        })
        .transpose()
    }

    /// why: fails only when saved preferences cannot be read, so they are never overwritten.
    pub fn open_prefs(data_dir: &Path) -> Result<OpenedPrefs> {
        let prefs = read_prefs(data_dir)?.unwrap_or_default();
        Ok(OpenedPrefs {
            prefs,
            notice: None,
        })
    }

    pub fn save_prefs(_data_dir: &Path, prefs: &UiPrefs) -> Result<()> {
        storage()?
            .set_item(STORAGE_KEY, &serde_json::to_string_pretty(prefs)?)
            .map_err(|error| anyhow::anyhow!("saving {STORAGE_KEY}: {error:?}"))
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{open_prefs, read_prefs, save_prefs};

#[cfg(not(target_arch = "wasm32"))]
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
    fn a_fresh_mac_starts_with_default_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let opened = open_prefs(dir.path()).unwrap();
        assert!(opened.notice.is_none());
        assert_eq!(opened.prefs, UiPrefs::default());
    }
}
