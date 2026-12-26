//! The preferences every window shares. Only this writes their file.

use roger_core::NativeEvent;
use roger_state::prefs::{open_prefs, read_prefs, save_prefs, Notice, UiPrefs};
use std::path::{Path, PathBuf};

pub(super) struct SharedPrefs {
    pub(super) prefs: UiPrefs,
    /// Where changes are kept. Without it they last until the app closes.
    dir: Option<PathBuf>,
    pub(super) notice: Option<NativeEvent>,
}

impl SharedPrefs {
    pub(super) fn open(data_dir: Option<&Path>, read_only: bool) -> Self {
        let Some(dir) = data_dir else {
            return Self::unsaved(UiPrefs::default(), None);
        };
        if read_only {
            return match read_prefs(dir) {
                Ok(prefs) => Self::unsaved(prefs.unwrap_or_default(), None),
                Err(error) => Self::unsaved(UiPrefs::default(), Some(format!("{error:#}"))),
            };
        }
        match open_prefs(dir) {
            Ok(opened) => Self {
                prefs: opened.prefs,
                dir: Some(dir.to_path_buf()),
                notice: opened.notice.map(|notice| match notice {
                    Notice::Info(message) => NativeEvent::Info(message),
                    Notice::Error(message) => NativeEvent::Failed(message),
                }),
            },
            Err(error) => Self::unsaved(
                UiPrefs::default(),
                Some(format!(
                    "Your saved approvals and settings can't be read, so changes won't be kept: {error:#}"
                )),
            ),
        }
    }

    fn unsaved(prefs: UiPrefs, error: Option<String>) -> Self {
        Self {
            prefs,
            dir: None,
            notice: error.map(NativeEvent::Failed),
        }
    }

    pub(super) fn is_writable(&self) -> bool {
        self.dir.is_some()
    }

    pub(super) fn save(&mut self, prefs: UiPrefs) -> anyhow::Result<()> {
        self.prefs = prefs;
        match &self.dir {
            Some(dir) => save_prefs(dir, &self.prefs),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_mode_and_the_demo_never_write_or_import() {
        let dir = tempfile::tempdir().unwrap();
        for prefs in [
            SharedPrefs::open(Some(dir.path()), true),
            SharedPrefs::open(None, false),
        ] {
            assert!(!prefs.is_writable());
            assert_eq!(prefs.prefs.legacy_import, None);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn damaged_preferences_are_reported_and_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(roger_state::prefs::PREFS_FILE);
        std::fs::write(&file, "{ nope").unwrap();
        let mut prefs = SharedPrefs::open(Some(dir.path()), false);
        assert!(matches!(prefs.notice, Some(NativeEvent::Failed(_))));
        assert!(!prefs.is_writable());
        prefs.save(UiPrefs::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ nope");
    }
}
