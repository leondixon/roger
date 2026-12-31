#![cfg(unix)]

use super::key_file::{resolve_linux_key_path, KeyPlace};
use super::*;
use std::os::unix::fs::PermissionsExt;
use std::sync::Barrier;

struct Machine {
    root: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("roger-secrets-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        Self { root }
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn place(&self) -> KeyPlace {
        KeyPlace::per_folder(&self.root.join("home"), &self.data())
    }

    fn store(&self) -> SecretStore {
        SecretStore::open_at(&self.data(), self.place())
    }

    fn save_key(&self, key: &Key) {
        write_private(&self.place().path, B64.encode(key).as_bytes()).unwrap();
    }

    fn save_sealed(&self, key: &Key, values: &[(&str, &str)]) {
        let entries: Entries = values
            .iter()
            .map(|(name, value)| (name.to_string(), seal(key, name, value).unwrap()))
            .collect();
        self.save(&entries);
    }

    fn save(&self, entries: &Entries) {
        write_private(
            &self.data().join("mcp_secrets.json"),
            &serde_json::to_vec(entries).unwrap(),
        )
        .unwrap();
    }

    fn damage(&self, name: &str) {
        let path = self.data().join("mcp_secrets.json");
        let mut entries: Entries = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        entries.insert(name.to_string(), B64.encode([7u8; 40]));
        self.save(&entries);
    }

    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut folders = vec![self.root.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = fs::read(&path).unwrap();
                    found.insert(path, bytes);
                }
            }
        }
        found
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const VALUES: [(&str, &str); 2] = [("github/acme", "first"), ("mcp/api/oauth", "second")];

fn new_key() -> Key {
    random().unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn assert_every_use_fails(store: &SecretStore, expected: &str) {
    let replacement = BTreeMap::from([("mcp/new".to_string(), "new".to_string())]);
    for error in [
        store.get("github/acme").unwrap_err(),
        store.set("github/other", "new").unwrap_err(),
        store.export_prefix("").unwrap_err(),
        store.replace_prefix("mcp/", &replacement).unwrap_err(),
    ] {
        assert!(error.starts_with(expected), "{error}");
    }
}

#[test]
fn a_damaged_entry_is_named_and_the_rest_stay_usable() {
    let machine = Machine::new();
    let key = new_key();
    machine.save_key(&key);
    machine.save_sealed(&key, &VALUES);
    machine.damage("mcp/api/oauth");

    let store = machine.store();
    assert_eq!(store.get("github/acme").unwrap().as_deref(), Some("first"));
    for error in [
        store.get("mcp/api/oauth").unwrap_err(),
        store.export_prefix("").unwrap_err(),
    ] {
        assert!(
            error.starts_with("The saved key 'mcp/api/oauth'"),
            "{error}"
        );
    }
    assert_eq!(store.export_prefix("github/").unwrap().len(), 1);
    store.set("mcp/new", "third").unwrap();
    store.set("mcp/api/oauth", "again").unwrap();
    assert_eq!(store.export_prefix("").unwrap().len(), 3);
}

#[test]
fn a_missing_damaged_or_wrong_key_fails_every_use_and_keeps_every_entry() {
    let machine = Machine::new();
    machine.save_sealed(&new_key(), &VALUES);
    let path = machine.place().path;
    let command = format!(
        "roger-backend secrets reset --data-dir '{}'",
        machine.data().display()
    );

    for (content, expected) in [
        (None, "Roger's key file is missing"),
        (Some("not a key".to_string()), "Roger's key file is damaged"),
        (Some(B64.encode(new_key())), "The key in "),
    ] {
        if let Some(content) = content {
            let _ = fs::remove_file(&path);
            write_private(&path, content.as_bytes()).unwrap();
        }
        let before = machine.files();
        let store = machine.store();
        assert_every_use_fails(&store, expected);
        let error = store.get("github/acme").unwrap_err();
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains(&command), "{error}");
        assert!(store.contains("github/acme"));
        assert_eq!(machine.files(), before);
    }
}

#[test]
fn replacing_every_entry_needs_no_old_key() {
    let machine = Machine::new();
    machine.save_sealed(&new_key(), &VALUES);

    let replacement = BTreeMap::from([("mcp/new".to_string(), "new".to_string())]);
    let store = machine.store();
    assert_eq!(store.replace_prefix("", &replacement).unwrap(), 1);
    assert_eq!(store.export_prefix("").unwrap(), replacement);
}

#[test]
fn a_fresh_folder_makes_its_own_private_key_file() {
    let machine = Machine::new();

    let store = machine.store();
    assert_eq!(store.get("github/acme").unwrap(), None);
    assert!(store.export_prefix("").unwrap().is_empty());
    store.set("github/acme", "first").unwrap();
    assert_eq!(
        machine
            .store()
            .get("github/acme")
            .unwrap()
            .as_deref(),
        Some("first")
    );
    let path = machine.place().path;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[test]
fn creators_at_the_same_time_end_with_one_key() {
    let machine = Machine::new();
    let barrier = Barrier::new(8);
    let keys: Vec<Key> = std::thread::scope(|scope| {
        let creators: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let store = machine.store();
                    barrier.wait();
                    store
                        .current_or_new(&mut None)
                        .unwrap_or_else(|fault| panic!("{}", fault.message(&machine.data())))
                })
            })
            .collect();
        creators.into_iter().map(|c| c.join().unwrap()).collect()
    });
    assert!(keys.iter().all(|key| *key == keys[0]));
    let folder = machine
        .place()
        .path
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
}

#[test]
fn files_other_users_can_open_are_refused_with_the_fix() {
    let machine = Machine::new();
    machine
        .store()
        .set("github/acme", "first")
        .unwrap();

    for path in [
        machine.place().path,
        machine.data().join("mcp_secrets.json"),
    ] {
        chmod(&path, 0o640);
        let store = machine.store();
        let fix = format!("chmod 600 '{}'", path.display());
        for error in [
            store.get("github/acme").unwrap_err(),
            store.set("github/acme", "other").unwrap_err(),
            store.reset().unwrap_err(),
        ] {
            assert!(error.contains(&fix), "{error}");
        }
        chmod(&path, 0o600);
        assert_eq!(store.get("github/acme").unwrap().as_deref(), Some("first"));
    }
}

#[test]
fn each_data_folder_has_its_own_key_file_whatever_path_leads_to_it() {
    let machine = Machine::new();
    let home = machine.root.join("home");
    let place = |data: &Path| KeyPlace::per_folder(&home, data).path;

    let later = machine.root.join("later");
    let link = machine.root.join("link");
    std::os::unix::fs::symlink(&machine.root, &link).unwrap();
    let before_it_exists = place(&link.join("later"));
    fs::create_dir_all(&later).unwrap();

    assert_eq!(before_it_exists, place(&later));
    assert_ne!(place(&machine.data()), place(&later));
    assert!(place(&later).starts_with(home.join(".config/roger/keys")));
}

#[test]
fn forgetting_a_folder_key_never_removes_the_shared_one() {
    let machine = Machine::new();
    let store = machine.store();
    store.set("check", "ok").unwrap();
    store.forget_folder_key().unwrap();
    assert!(!machine.place().path.exists());

    let home = machine.root.join("home");
    let shared = KeyPlace::shared(None, Some(&home), &machine.data());
    let path = shared.path.clone();
    let store = SecretStore::open_at(&machine.data(), shared);
    store.remove("check").unwrap();
    store.set("check", "ok").unwrap();
    store.forget_folder_key().unwrap();
    assert!(path.exists());
}

#[test]
fn reset_refuses_while_every_key_opens_and_otherwise_sets_files_aside() {
    let machine = Machine::new();
    let key = new_key();
    machine.save_key(&key);
    machine.save_sealed(&key, &VALUES);
    let before = machine.files();

    let error = machine.store().reset().unwrap_err();
    assert!(error.starts_with("There is nothing to reset"), "{error}");
    assert_eq!(machine.files(), before);

    fs::remove_file(machine.place().path).unwrap();
    let report = machine.store().reset().unwrap();
    let [(from, to)] = report.moved.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!(from, &machine.data().join("mcp_secrets.json"));
    assert_eq!(Some(&fs::read(to).unwrap()), before.get(from));
    assert_eq!(mode(to), 0o600);
    machine.store().set("github/acme", "new").unwrap();
}

#[test]
fn reset_moves_the_key_only_when_the_key_itself_is_damaged() {
    let machine = Machine::new();
    let home = machine.root.join("home");
    let shared = KeyPlace::shared(None, Some(&home), &machine.data());
    let store = SecretStore::open_at(&machine.data(), shared.clone());
    for (name, value) in VALUES {
        store.set(name, value).unwrap();
    }
    machine.damage("mcp/api/oauth");

    let first = store.reset().unwrap();
    assert_eq!(first.moved.len(), 1);
    assert!(shared.path.exists());

    for (name, value) in VALUES {
        store.set(name, value).unwrap();
    }
    write_private(&shared.path, b"not a key").unwrap();
    let damaged = SecretStore::open_at(&machine.data(), shared.clone());
    let second = damaged.reset().unwrap();
    assert_eq!(second.moved.len(), 2);
    assert_ne!(first.moved[0].1, second.moved[0].1);
    assert!(first.moved[0].1.exists());
    assert!(!shared.path.exists());
    damaged.set("github/acme", "new").unwrap();
}

#[test]
fn linux_key_path_respects_xdg_config_home_and_falls_back_to_home() {
    assert_eq!(
        resolve_linux_key_path(Some("/custom/config"), Some(Path::new("/home/alice"))),
        Some(PathBuf::from("/custom/config/roger/mcp_secrets.key"))
    );
    assert_eq!(
        resolve_linux_key_path(Some("   "), Some(Path::new("/home/alice"))),
        Some(PathBuf::from("/home/alice/.config/roger/mcp_secrets.key"))
    );
    assert_eq!(
        resolve_linux_key_path(None, Some(Path::new("/home/alice"))),
        Some(PathBuf::from("/home/alice/.config/roger/mcp_secrets.key"))
    );
    assert_eq!(resolve_linux_key_path(None, None), None);
}

#[test]
fn a_linux_key_in_the_data_folder_moves_to_the_config_folder() {
    let machine = Machine::new();
    let key = new_key();
    let legacy = machine.data().join("mcp_secrets.key");
    write_private(&legacy, B64.encode(key).as_bytes()).unwrap();
    machine.save_sealed(&key, &VALUES);

    let place = KeyPlace::shared(None, Some(&machine.root.join("home")), &machine.data());
    let target = place.path.clone();
    let store = SecretStore::open_at(&machine.data(), place);
    store.settle_key();
    assert!(!legacy.exists());
    assert_eq!(mode(&target), 0o600);
    assert_eq!(store.get("github/acme").unwrap().as_deref(), Some("first"));
}
