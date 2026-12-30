use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

const PENDING_FILE: &str = "update-pending.json";
const ROLLED_BACK_FILE: &str = "update-rolled-back.json";
const FAILED_BOOTS: u32 = 3;
const CONFIRM_WITHIN: Duration = Duration::from_secs(3 * 60);
const ROLLED_BACK_EXIT: i32 = 75;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingUpdate {
    pub from_commit: String,
    pub to_commit: String,
    pub exe: PathBuf,
    pub boots: u32,
    pub swapped_at: String,
}

impl PendingUpdate {
    fn is_same_swap(&self, other: &Self) -> bool {
        self.swapped_at == other.swapped_at && self.to_commit == other.to_commit
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RolledBack {
    pub from_commit: String,
    pub to_commit: String,
    pub reason: String,
    pub at: String,
}

pub type Exit = Arc<dyn Fn(i32) + Send + Sync>;
pub type Restore = Arc<dyn Fn(&Path, &Path) -> io::Result<()> + Send + Sync>;

#[derive(Clone)]
pub struct Limits {
    pub failed_boots: u32,
    pub confirm_within: Duration,
    pub exit: Exit,
    pub restore: Restore,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            failed_boots: FAILED_BOOTS,
            confirm_within: CONFIRM_WITHIN,
            exit: Arc::new(|code| std::process::exit(code)),
            restore: Arc::new(restore_copy),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootCheck {
    Clean,
    Pending(PendingUpdate),
    RolledBack(RolledBack),
    NotRestored(RolledBack),
}

pub fn previous_build(exe: &Path) -> PathBuf {
    exe.with_extension("previous")
}

fn restore_copy(previous: &Path, exe: &Path) -> io::Result<()> {
    let staged = exe.with_extension("restore");
    fs::copy(previous, &staged)?;
    fs::File::open(&staged)?.sync_all()?;
    fs::rename(&staged, exe)
}

fn write_durably<T: Serialize>(data_dir: &Path, name: &str, value: &T) -> Result<(), String> {
    let path = data_dir.join(name);
    let staged = data_dir.join(format!("{name}.tmp"));
    let write = || -> io::Result<()> {
        fs::create_dir_all(data_dir)?;
        let mut file = fs::File::create(&staged)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        fs::rename(&staged, &path)?;
        fs::File::open(data_dir)?.sync_all()
    };
    write().map_err(|e| format!("write {}: {e}", path.display()))
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                eprintln!("[update] cannot read {}: {e}", path.display());
            }
            return None;
        }
    };
    match serde_json::from_slice(&raw) {
        Ok(value) => Some(value),
        Err(e) => {
            eprintln!("[update] ignoring unreadable {}: {e}", path.display());
            None
        }
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

pub fn pending(data_dir: &Path) -> Option<PendingUpdate> {
    read(&data_dir.join(PENDING_FILE))
}

pub fn arm(data_dir: &Path, exe: &Path, from_commit: &str, to_commit: &str) -> Result<(), String> {
    let update = PendingUpdate {
        from_commit: from_commit.to_string(),
        to_commit: to_commit.to_string(),
        exe: exe.to_path_buf(),
        boots: 0,
        swapped_at: now(),
    };
    write_durably(data_dir, PENDING_FILE, &update)
}

pub fn disarm(data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join(PENDING_FILE);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("remove {}: {e}", path.display())),
    }
}

pub fn take_rollback(data_dir: &Path) -> Option<RolledBack> {
    let path = data_dir.join(ROLLED_BACK_FILE);
    let rolled_back = read(&path)?;
    if let Err(e) = fs::remove_file(&path) {
        eprintln!("[update] cannot remove {}: {e}", path.display());
    }
    Some(rolled_back)
}

fn roll_back(data_dir: &Path, update: &PendingUpdate, reason: &str, limits: &Limits) -> BootCheck {
    let previous = previous_build(&update.exe);
    let restored = if previous.is_file() {
        (limits.restore)(&previous, &update.exe).map_err(|e| e.to_string())
    } else {
        Err("there is no previous build to restore".to_string())
    };
    let rolled_back = RolledBack {
        from_commit: update.from_commit.clone(),
        to_commit: update.to_commit.clone(),
        reason: match &restored {
            Ok(()) => reason.to_string(),
            Err(e) => format!("{reason}, and the old build was not restored: {e}"),
        },
        at: now(),
    };
    eprintln!(
        "[update] the update to {} failed: {}",
        rolled_back.to_commit, rolled_back.reason
    );
    if let Err(e) = write_durably(data_dir, ROLLED_BACK_FILE, &rolled_back) {
        eprintln!("[update] {e}");
    }
    if let Err(e) = disarm(data_dir) {
        eprintln!("[update] {e}");
    }
    match restored {
        Ok(()) => BootCheck::RolledBack(rolled_back),
        Err(_) => BootCheck::NotRestored(rolled_back),
    }
}

pub fn check_on_boot(data_dir: &Path, exe: &Path, limits: &Limits) -> BootCheck {
    let Some(mut update) = pending(data_dir).filter(|update| update.exe == exe) else {
        return BootCheck::Clean;
    };
    update.boots = update.boots.saturating_add(1);
    if update.boots > limits.failed_boots {
        let reason = format!(
            "the new build failed to start {} times",
            limits.failed_boots
        );
        return roll_back(data_dir, &update, &reason, limits);
    }
    if let Err(e) = write_durably(data_dir, PENDING_FILE, &update) {
        eprintln!("[update] {e}");
    }
    BootCheck::Pending(update)
}

#[derive(Clone)]
pub struct Watch {
    data_dir: PathBuf,
    update: PendingUpdate,
    confirmed: Arc<(Mutex<bool>, Condvar)>,
}

impl Watch {
    /// why: a newer update may have armed its own marker since this build started, and that one
    /// is not for this process to confirm.
    fn still_pending(&self) -> bool {
        pending(&self.data_dir).is_some_and(|current| current.is_same_swap(&self.update))
    }

    pub fn confirm(&self) {
        let (confirmed, wake) = &*self.confirmed;
        let mut confirmed = confirmed.lock().unwrap_or_else(PoisonError::into_inner);
        *confirmed = true;
        if self.still_pending() {
            if let Err(e) = disarm(&self.data_dir) {
                eprintln!("[update] {e}");
            }
        }
        wake.notify_all();
    }
}

pub fn watch(data_dir: &Path, update: PendingUpdate, limits: Limits) -> Watch {
    let watch = Watch {
        data_dir: data_dir.to_path_buf(),
        update,
        confirmed: Arc::default(),
    };
    let guard = watch.clone();
    std::thread::spawn(move || {
        let (confirmed, wake) = &*guard.confirmed;
        let lock = confirmed.lock().unwrap_or_else(PoisonError::into_inner);
        let (lock, _) = wake
            .wait_timeout_while(lock, limits.confirm_within, |confirmed| !*confirmed)
            .unwrap_or_else(PoisonError::into_inner);
        if *lock || !guard.still_pending() {
            return;
        }
        let reason = format!(
            "the new build did not come up within {}s",
            limits.confirm_within.as_secs()
        );
        let outcome = roll_back(&guard.data_dir, &guard.update, &reason, &limits);
        if matches!(outcome, BootCheck::RolledBack(_)) {
            (limits.exit)(ROLLED_BACK_EXIT);
        }
    });
    watch
}
