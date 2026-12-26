//! Imports from a database built here in Chromium's localStorage format. It holds overwritten and
//! deleted keys, Latin-1 and UTF-16 values, a compressed table with a log after it, and a second
//! origin with its own older rules.

use roger_state::prefs::{open_prefs, save_prefs, Notice, OpenedPrefs, UiPrefs, PREFS_FILE};
use rusty_leveldb::{CompressorId, Options, DB};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const PACKAGED: &str = "file://";
const DEV: &str = "http://127.0.0.1:4000";

fn leveldb(data_dir: &Path) -> PathBuf {
    data_dir.join("Local Storage/leveldb")
}

fn encoded(text: &str) -> Vec<u8> {
    if text.chars().all(|c| u32::from(c) < 256) {
        std::iter::once(1)
            .chain(text.chars().map(|c| c as u8))
            .collect()
    } else {
        std::iter::once(0)
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect()
    }
}

fn item_key(origin: &str, key: &str) -> Vec<u8> {
    [format!("_{origin}\0").into_bytes(), encoded(key)].concat()
}

fn set(db: &mut DB, origin: &str, key: &str, value: &str) {
    db.put(&item_key(origin, key), &encoded(value)).unwrap();
}

/// Chromium notes when each origin last changed, as a protobuf varint in field 1.
fn touch(db: &mut DB, origin: &str, mut at: u64) {
    let mut meta = vec![0x08];
    while at >= 0x80 {
        meta.push(at as u8 | 0x80);
        at >>= 7;
    }
    meta.push(at as u8);
    db.put(format!("META:{origin}").as_bytes(), &meta).unwrap();
}

fn rule(id: &str, project: &str, tool_key: &str, scope: &str) -> Value {
    json!({
        "id": id,
        "projectId": project,
        "projectName": "Shop",
        "toolKey": tool_key,
        "label": tool_key.split_once(':').unwrap().1,
        "scope": scope,
        "createdAt": "2026-01-02T03:04:05.000Z",
    })
}

fn old_app() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = leveldb(dir.path());
    std::fs::create_dir_all(&path).unwrap();
    let options = Options {
        write_buffer_size: 64 * 1024,
        compressor: rusty_leveldb::compressor::SnappyCompressor::ID,
        ..Default::default()
    };
    let mut db = DB::open(&path, options).unwrap();
    db.put(b"VERSION", b"1").unwrap();

    let stale = json!({ "p1": [rule("stale", "p1", "execute:rm -rf build", "always")] });
    set(
        &mut db,
        PACKAGED,
        "roger.savedApprovals",
        &stale.to_string(),
    );
    set(&mut db, PACKAGED, "roger.orbitStyle", "orbit");
    set(&mut db, PACKAGED, "roger.setup.seen", "1");
    let dev = json!({ "p1": [rule("dev-only", "p1", "execute:make", "always")] });
    set(&mut db, DEV, "roger.savedApprovals", &dev.to_string());
    touch(&mut db, DEV, 13_400_000_000_000_000);
    // Enough to move everything so far out of the log and into a table.
    for index in 0..6 {
        set(
            &mut db,
            PACKAGED,
            &format!("filler{index}"),
            &"x".repeat(60_000),
        );
    }

    db.delete(&item_key(PACKAGED, "roger.setup.seen")).unwrap();
    let approvals = json!({
        "p1": [
            rule("a", "p1", "execute:run npm test", "always"),
            rule("b", "p1", "edit:café ☕.ts", "always"),
            rule("wide", "p1", "execute:x", "session"),
        ],
        "p2": [
            rule("c", "p2", "execute:run npm test", "always"),
            rule("misfiled", "p1", "execute:y", "always"),
        ],
        "p3": "nope",
    });
    let shortcuts = json!({ "version": 1, "bindings": [{
        "id": "s1",
        "keys": "mod+shift+x",
        "action": { "type": "command", "command": "search" },
        "enabled": true,
    }] });
    for (key, value) in [
        ("roger.savedApprovals", approvals.to_string()),
        ("roger.shortcuts.v1", shortcuts.to_string()),
        ("roger.plainView", "true".into()),
        ("roger.orbitStyle", "orbit25light".into()),
        ("roger.repoNetworkViewMode", "graph".into()),
        (
            "roger.orchestrator.collapsedThreadSections",
            json!(["done", "café"]).to_string(),
        ),
        (
            "clankers.orchestrator.acknowledgedTaskIds",
            json!(["otask_1"]).to_string(),
        ),
        (
            "roger.orchestrator.dismissedEndedTasks",
            json!({ "otask_2": 1_767_000_000_000_i64 }).to_string(),
        ),
        (
            "roger.slackPanel",
            json!({ "paneCollapsed": true }).to_string(),
        ),
        (
            "roger.linearPane",
            json!({
                "paneCollapsed": false,
                "groupOverrides": { "todo": true },
                "filters": {},
                "assignee": "all",
            })
            .to_string(),
        ),
        (
            "roger.orchestrator.replyCards.v1",
            json!({ "chatId": "c1", "cards": [] }).to_string(),
        ),
    ] {
        set(&mut db, PACKAGED, key, &value);
    }
    touch(&mut db, PACKAGED, 13_400_000_000_000_001);
    db.flush().unwrap();
    db.close().unwrap();
    dir
}

/// The one database file with this ending or name, holding more than a header.
fn part(data_dir: &Path, name: &str) -> PathBuf {
    let found: Vec<PathBuf> = std::fs::read_dir(leveldb(data_dir))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let file = path.file_name().unwrap().to_string_lossy();
            file.ends_with(name) || file.starts_with(name)
        })
        .collect();
    assert!(!found.is_empty(), "no {name} in the database");
    found
        .into_iter()
        .max_by_key(|path| std::fs::metadata(path).unwrap().len())
        .unwrap()
}

fn contents(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}

fn rule_ids(prefs: &UiPrefs) -> Vec<&str> {
    prefs
        .approvals
        .iter()
        .map(|rule| rule.id.as_str())
        .collect()
}

fn error(opened: &OpenedPrefs) -> &str {
    match &opened.notice {
        Some(Notice::Error(message)) => message,
        Some(Notice::Info(message)) => panic!("not an error: {message}"),
        None => panic!("no notice"),
    }
}

fn assert_pending(data_dir: &Path, opened: &OpenedPrefs) {
    assert!(error(opened).contains("try again"), "{}", error(opened));
    assert!(opened.prefs.legacy_import.is_none());
    assert!(opened.prefs.approvals.is_empty());
    assert!(!data_dir.join(PREFS_FILE).exists());
}

#[test]
fn rules_keep_their_exact_project_and_action() {
    let dir = old_app();
    let prefs = open_prefs(dir.path()).unwrap().prefs;
    let scopes: Vec<_> = prefs
        .approvals
        .iter()
        .map(|rule| {
            (
                rule.id.as_str(),
                rule.project_id.as_str(),
                rule.tool_key.as_str(),
            )
        })
        .collect();
    assert_eq!(
        scopes,
        [
            ("a", "p1", "execute:run npm test"),
            ("b", "p1", "edit:café ☕.ts"),
            ("c", "p2", "execute:run npm test"),
        ]
    );
}

#[test]
fn overwritten_rules_and_the_other_copy_of_the_app_are_left_behind() {
    let dir = old_app();
    let prefs = open_prefs(dir.path()).unwrap().prefs;
    assert!(!rule_ids(&prefs).contains(&"stale"));
    assert!(!rule_ids(&prefs).contains(&"dev-only"));
    assert_eq!(
        prefs.legacy_import.unwrap().origin.as_deref(),
        Some("file://")
    );
}

#[test]
fn malformed_rules_are_skipped_and_named() {
    let dir = old_app();
    let opened = open_prefs(dir.path()).unwrap();
    let skipped = &opened.prefs.legacy_import.as_ref().unwrap().skipped;
    assert_eq!(
        *skipped,
        [
            "the saved approval “x”",
            "the saved approval “y”",
            "the saved approvals of project p3",
        ]
    );
    assert!(error(&opened).contains("Brought over 3 saved approvals"));
}

#[test]
fn shortcuts_and_view_choices_come_over() {
    let dir = old_app();
    let prefs = open_prefs(dir.path()).unwrap().prefs;
    assert_eq!(prefs.shortcuts[0].keys, "CommandOrControl+Shift+X");
    assert!(prefs.plain_view);
    assert_eq!(prefs.orbit_style.as_deref(), Some("orbit25light"));
    assert_eq!(prefs.canvas_view.as_deref(), Some("graph"));
    assert_eq!(prefs.collapsed_thread_sections, ["done", "café"]);
    assert_eq!(prefs.acknowledged_task_ids, ["otask_1"]);
    assert_eq!(prefs.dismissed_ended_tasks["otask_2"], 1_767_000_000_000);
    assert!(prefs.slack_pane_collapsed);
    assert!(prefs.linear_pane.group_overrides["todo"]);
    assert_eq!(prefs.linear_pane.assignee.as_deref(), Some("all"));
    assert!(!prefs.setup_seen, "the key was deleted in the old app");
}

#[test]
fn a_revoked_rule_never_comes_back() {
    let dir = old_app();
    let mut prefs = open_prefs(dir.path()).unwrap().prefs;
    assert!(prefs.revoke_rule("a"));
    save_prefs(dir.path(), &prefs).unwrap();
    let reopened = open_prefs(dir.path()).unwrap();
    assert_eq!(rule_ids(&reopened.prefs), ["b", "c"]);
    assert!(reopened.notice.is_none());
}

#[test]
fn a_rule_revoked_before_a_late_import_stays_revoked() {
    let dir = old_app();
    let source = leveldb(dir.path());
    let hidden = dir.path().join("hidden");
    std::fs::rename(source.join("CURRENT"), &hidden).unwrap();
    let mut prefs = open_prefs(dir.path()).unwrap().prefs;
    let mut rule = open_prefs(old_app().path()).unwrap().prefs.approvals[0].clone();
    rule.id = "native".into();
    prefs.approvals.push(rule);
    assert!(prefs.revoke_rule("native"));
    prefs.revoke_project("p2");
    save_prefs(dir.path(), &prefs).unwrap();

    std::fs::rename(&hidden, source.join("CURRENT")).unwrap();
    assert_eq!(rule_ids(&open_prefs(dir.path()).unwrap().prefs), ["b"]);
}

#[test]
fn the_old_database_is_never_written() {
    let dir = old_app();
    let before = contents(&leveldb(dir.path()));
    open_prefs(dir.path()).unwrap();
    assert_eq!(contents(&leveldb(dir.path())), before);
}

#[test]
fn a_running_old_app_does_not_block_the_import() {
    let dir = old_app();
    let lock = std::fs::File::create(leveldb(dir.path()).join("LOCK")).unwrap();
    lock.lock().unwrap();
    assert_eq!(
        rule_ids(&open_prefs(dir.path()).unwrap().prefs),
        ["a", "b", "c"]
    );
}

#[test]
fn an_unreadable_database_is_reported_and_retried() {
    use std::os::unix::fs::PermissionsExt;
    let dir = old_app();
    let table = part(dir.path(), ".ldb");
    std::fs::set_permissions(&table, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_pending(dir.path(), &open_prefs(dir.path()).unwrap());

    std::fs::set_permissions(&table, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        rule_ids(&open_prefs(dir.path()).unwrap().prefs),
        ["a", "b", "c"]
    );
}

#[test]
fn a_corrupt_database_is_reported_and_retried() {
    for name in [".log", ".ldb", "MANIFEST-", "CURRENT"] {
        let dir = old_app();
        let path = part(dir.path(), name);
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        for byte in &mut bytes[middle..] {
            *byte ^= 0x5a;
        }
        std::fs::write(&path, bytes).unwrap();
        let opened = open_prefs(dir.path()).unwrap();
        assert_pending(dir.path(), &opened);
    }
}
