use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::ffi::c_int;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub const BACKUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_DELAY_ON_ERROR: Duration = Duration::from_secs(60 * 60);
pub const MAX_BACKUPS: usize = 14;
pub const BACKUP_PREFIX: &str = "roger-hub-backup-";
pub const BACKUP_SUFFIX: &str = ".db";
// why: a write from another connection between steps restarts the copy, so a busy hub would never finish one.
const ALL_PAGES_IN_ONE_STEP: c_int = c_int::MAX;
const BUSY_RETRY_PAUSE: Duration = Duration::from_millis(25);
const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub fn backups_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("backups")
}

pub fn format_backup_filename(ts: DateTime<Utc>) -> String {
    format!(
        "{BACKUP_PREFIX}{}-{:06}Z{BACKUP_SUFFIX}",
        ts.format("%Y%m%dT%H%M%S"),
        ts.timestamp_subsec_micros()
    )
}

pub fn parse_backup_filename(name: &str) -> Option<DateTime<Utc>> {
    let middle = name
        .strip_prefix(BACKUP_PREFIX)?
        .strip_suffix(BACKUP_SUFFIX)?;
    if middle.len() != 23 || !middle.is_ascii() {
        return None;
    }
    let bytes = middle.as_bytes();
    if bytes[15] != b'-' || bytes[22] != b'Z' {
        return None;
    }
    let dt_part = &middle[..15];
    let micros_part = &middle[16..22];
    if !micros_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(dt_part, "%Y%m%dT%H%M%S").ok()?;
    let micros: u32 = micros_part.parse().ok()?;
    if micros >= 1_000_000 {
        return None;
    }
    let ts = DateTime::<Utc>::from_naive_utc_and_offset(
        naive + chrono::Duration::microseconds(i64::from(micros)),
        Utc,
    );
    (format_backup_filename(ts) == name).then_some(ts)
}

pub fn list_backups(dir: &Path) -> Result<Vec<(DateTime<Utc>, PathBuf)>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read {}: {e}", dir.display())),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|e| format!("stat {}: {e}", entry.path().display()))?;
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if let Some(ts) = parse_backup_filename(&name) {
            found.push((ts, entry.path()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    Ok(found)
}

pub fn newest_backup_time(dir: &Path) -> Result<Option<DateTime<Utc>>, String> {
    Ok(list_backups(dir)?.into_iter().next().map(|(ts, _)| ts))
}

pub fn next_backup_delay(
    dir: &Path,
    now: DateTime<Utc>,
    interval: Duration,
) -> Result<Duration, String> {
    let Some(newest) = newest_backup_time(dir)? else {
        return Ok(Duration::ZERO);
    };
    let age = now.signed_duration_since(newest);
    if age <= chrono::Duration::zero() {
        return Ok(interval);
    }
    let age_std = age.to_std().unwrap_or(Duration::ZERO);
    if age_std >= interval {
        Ok(Duration::ZERO)
    } else {
        Ok(interval - age_std)
    }
}

fn choose_backup_path(dir: &Path, mut ts: DateTime<Utc>) -> PathBuf {
    loop {
        let candidate = dir.join(format_backup_filename(ts));
        if !candidate.exists() {
            return candidate;
        }
        ts += chrono::Duration::microseconds(1);
    }
}

fn cleanup_temp_files(tmp_path: &Path) {
    let _ = fs::remove_file(tmp_path);
    if let Some(base) = tmp_path.to_str() {
        for suffix in ["-journal", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{base}{suffix}"));
        }
    }
}

fn create_private_empty_file(path: &Path) -> Result<(), String> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .map(|_| ())
        .map_err(|e| format!("create {}: {e}", path.display()))
}

fn enforce_private_mode(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("chmod 0600 {}: {e}", path.display()))?;
    }
    let _ = path;
    Ok(())
}

pub fn prune_old_backups(dir: &Path, keep: usize) -> Result<usize, String> {
    let backups = list_backups(dir)?;
    let mut removed = 0usize;
    for (_, path) in backups.into_iter().skip(keep) {
        fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
        removed += 1;
    }
    Ok(removed)
}

pub fn create_backup(db_path: &Path, dir: &Path, now: DateTime<Utc>) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let tmp_path = dir.join(format!(".roger-hub-backup-{}.tmp", Uuid::new_v4().simple()));
    create_private_empty_file(&tmp_path)?;

    let write_result = (|| -> Result<PathBuf, String> {
        let src = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("open source db {}: {e}", db_path.display()))?;
        src.busy_timeout(SQLITE_BUSY_TIMEOUT)
            .map_err(|e| format!("set source busy timeout: {e}"))?;

        let mut dst = Connection::open(&tmp_path)
            .map_err(|e| format!("open backup temp {}: {e}", tmp_path.display()))?;
        dst.busy_timeout(SQLITE_BUSY_TIMEOUT)
            .map_err(|e| format!("set backup busy timeout: {e}"))?;

        let backup = Backup::new(&src, &mut dst)
            .map_err(|e| format!("start SQLite backup: {e}"))?;
        backup
            .run_to_completion(ALL_PAGES_IN_ONE_STEP, BUSY_RETRY_PAUSE, None)
            .map_err(|e| format!("run SQLite backup: {e}"))?;
        drop(backup);
        // why: a copy left in WAL mode cannot be opened read-only without its side files.
        dst.pragma_update(None, "journal_mode", "DELETE")
            .map_err(|e| format!("make backup a single file: {e}"))?;

        dst.close()
            .map_err(|(_, e)| format!("close backup temp: {e}"))?;
        drop(src);

        enforce_private_mode(&tmp_path)?;
        File::open(&tmp_path)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("sync {}: {e}", tmp_path.display()))?;

        let final_path = choose_backup_path(dir, now);
        fs::rename(&tmp_path, &final_path).map_err(|e| {
            format!(
                "rename {} to {}: {e}",
                tmp_path.display(),
                final_path.display()
            )
        })?;
        Ok(final_path)
    })();

    let final_path = match write_result {
        Ok(path) => path,
        Err(e) => {
            cleanup_temp_files(&tmp_path);
            return Err(e);
        }
    };

    prune_old_backups(dir, MAX_BACKUPS)?;
    Ok(final_path)
}

pub fn maybe_backup_now(
    db_path: &Path,
    dir: &Path,
    now: DateTime<Utc>,
    interval: Duration,
) -> Result<Option<PathBuf>, String> {
    if !next_backup_delay(dir, now, interval)?.is_zero() {
        return Ok(None);
    }
    create_backup(db_path, dir, now).map(Some)
}

pub fn spawn_hub_backup_task(data_dir: PathBuf) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let db_path = data_dir.join("clankers.db");
        let dir = backups_dir(&data_dir);

        let startup_db = db_path.clone();
        let startup_dir = dir.clone();
        let startup = tokio::task::spawn_blocking(move || {
            maybe_backup_now(&startup_db, &startup_dir, Utc::now(), BACKUP_INTERVAL)
        })
        .await;

        let mut delay = match startup {
            Ok(Ok(Some(path))) => {
                eprintln!("[hub-backup] saved {}", path.display());
                BACKUP_INTERVAL
            }
            Ok(Ok(None)) => next_backup_delay(&dir, Utc::now(), BACKUP_INTERVAL)
                .unwrap_or(BACKUP_INTERVAL),
            Ok(Err(e)) => {
                eprintln!("[hub-backup] startup backup failed: {e}");
                RETRY_DELAY_ON_ERROR
            }
            Err(e) => {
                eprintln!("[hub-backup] startup backup task panicked: {e}");
                RETRY_DELAY_ON_ERROR
            }
        };

        loop {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let db_for_job = db_path.clone();
            let dir_for_job = dir.clone();
            let result = tokio::task::spawn_blocking(move || {
                create_backup(&db_for_job, &dir_for_job, Utc::now())
            })
            .await;

            match result {
                Ok(Ok(path)) => {
                    eprintln!("[hub-backup] saved {}", path.display());
                    delay = BACKUP_INTERVAL;
                }
                Ok(Err(e)) => {
                    eprintln!("[hub-backup] backup failed: {e}");
                    delay = RETRY_DELAY_ON_ERROR;
                }
                Err(e) => {
                    eprintln!("[hub-backup] backup task panicked: {e}");
                    delay = RETRY_DELAY_ON_ERROR;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::models::CreateChatReq;
    use chrono::TimeZone;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-hub-backup-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_backup_filename_accepts_only_generated_names() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 27, 12, 5, 30).unwrap()
            + chrono::Duration::microseconds(123_456);
        let name = format_backup_filename(ts);
        assert_eq!(name, "roger-hub-backup-20261227T120530-123456Z.db");
        assert_eq!(parse_backup_filename(&name), Some(ts));

        for invalid in [
            "manual.db",
            "clankers.db",
            "roger-hub-backup-custom.db",
            "roger-hub-backup-20261227T120530Z.db",
            "roger-hub-backup-20261227T120530-123456Z.db.bak",
            ".roger-hub-backup-1234.tmp",
            "roger-hub-backup-20261399T999999-000000Z.db",
            "roger-hub-backup-20261227T120530-abcdefZ.db",
        ] {
            assert_eq!(parse_backup_filename(invalid), None, "unexpected match for {invalid}");
        }
    }

    #[test]
    fn backup_succeeds_during_concurrent_writes_and_passes_integrity_check() {
        let data_dir = temp_dir("concurrent");
        let db = Database::open(&data_dir).unwrap();

        let payload = "x".repeat(4096);
        let mut seed_ids = Vec::new();
        for i in 0..80 {
            let chat = db
                .create_chat(CreateChatReq {
                    title: Some(format!("seed-{i}-{payload}")),
                    model: None,
                    agent_id: None,
                    project_id: None,
                    branch: None,
                    worktree_path: None,
                })
                .unwrap();
            seed_ids.push(chat.id);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let writes = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Barrier::new(2));

        let writer_db = db.clone();
        let writer_stop = stop.clone();
        let writer_writes = writes.clone();
        let writer_started = started.clone();
        let writer = std::thread::spawn(move || {
            writer_started.wait();
            let mut n = 0usize;
            while !writer_stop.load(Ordering::Relaxed) {
                writer_db
                    .create_chat(CreateChatReq {
                        title: Some(format!("concurrent-write-{n}")),
                        model: None,
                        agent_id: None,
                        project_id: None,
                        branch: None,
                        worktree_path: None,
                    })
                    .unwrap();
                writer_writes.fetch_add(1, Ordering::Relaxed);
                n += 1;
            }
        });

        started.wait();
        while writes.load(Ordering::Relaxed) < 5 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let writes_before = writes.load(Ordering::Relaxed);

        let bdir = backups_dir(&data_dir);
        let mut backup_path = PathBuf::new();
        for _ in 0..20 {
            backup_path = create_backup(&data_dir.join("clankers.db"), &bdir, Utc::now()).unwrap();
        }

        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        assert!(
            writes.load(Ordering::Relaxed) > writes_before,
            "expected writes to carry on between and during backups"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&backup_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let leftover_tmps: Vec<_> = fs::read_dir(&bdir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());

        let conn =
            Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");

        let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check").unwrap();
        let fk_violations: usize = fk_stmt.query_map([], |_| Ok(())).unwrap().count();
        assert_eq!(fk_violations, 0);

        let total_chats: i64 = conn
            .query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert!(total_chats >= seed_ids.len() as i64);

        for id in &seed_ids {
            let exists: i64 = conn
                .query_row("SELECT COUNT(*) FROM chats WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(exists, 1);
        }

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn retention_keeps_newest_14_and_never_deletes_other_files() {
        let data_dir = temp_dir("retention");
        let _db = Database::open(&data_dir).unwrap();
        let db_path = data_dir.join("clankers.db");
        let bdir = backups_dir(&data_dir);
        fs::create_dir_all(&bdir).unwrap();

        let keep_manual = bdir.join("manual-backup.db");
        let keep_notes = bdir.join("notes.txt");
        let keep_similar = bdir.join("roger-hub-backup-manual.db");
        let keep_subdir = bdir.join("roger-hub-backup-20200101T000000-000000Z.db");
        fs::write(&keep_manual, b"manual").unwrap();
        fs::write(&keep_notes, b"notes").unwrap();
        fs::write(&keep_similar, b"similar").unwrap();
        fs::create_dir_all(&keep_subdir).unwrap();

        let base = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let mut created = Vec::new();
        for day in 0..17 {
            let ts = base + chrono::Duration::days(day);
            let path = create_backup(&db_path, &bdir, ts).unwrap();
            created.push(path);
        }

        let remaining = list_backups(&bdir).unwrap();
        assert_eq!(remaining.len(), MAX_BACKUPS);

        for old in &created[..3] {
            assert!(!old.exists(), "expected oldest backup {} pruned", old.display());
        }
        for recent in &created[3..] {
            assert!(recent.exists(), "expected recent backup {} kept", recent.display());
        }

        assert!(keep_manual.is_file());
        assert!(keep_notes.is_file());
        assert!(keep_similar.is_file());
        assert!(keep_subdir.is_dir());

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn startup_backup_runs_when_missing_or_over_24h_and_skips_when_recent() {
        let data_dir = temp_dir("schedule");
        let _db = Database::open(&data_dir).unwrap();
        let db_path = data_dir.join("clankers.db");
        let bdir = backups_dir(&data_dir);

        let t0 = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
        assert_eq!(next_backup_delay(&bdir, t0, BACKUP_INTERVAL).unwrap(), Duration::ZERO);
        let first = maybe_backup_now(&db_path, &bdir, t0, BACKUP_INTERVAL).unwrap();
        assert!(first.is_some());

        let t1 = t0 + chrono::Duration::hours(2);
        assert_eq!(
            next_backup_delay(&bdir, t1, BACKUP_INTERVAL).unwrap(),
            Duration::from_secs(22 * 60 * 60)
        );
        let skipped = maybe_backup_now(&db_path, &bdir, t1, BACKUP_INTERVAL).unwrap();
        assert!(skipped.is_none());
        assert_eq!(list_backups(&bdir).unwrap().len(), 1);

        let t2 = t0 + chrono::Duration::hours(24) + chrono::Duration::seconds(1);
        assert_eq!(next_backup_delay(&bdir, t2, BACKUP_INTERVAL).unwrap(), Duration::ZERO);
        let second = maybe_backup_now(&db_path, &bdir, t2, BACKUP_INTERVAL).unwrap();
        assert!(second.is_some());
        assert_eq!(list_backups(&bdir).unwrap().len(), 2);

        let _ = fs::remove_dir_all(&data_dir);
    }
}
