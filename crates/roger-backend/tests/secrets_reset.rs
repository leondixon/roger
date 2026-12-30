#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use uuid::Uuid;

const SEALED: &str = "bm90IGEgcmVhbCBzZWFsZWQgdmFsdWU=";

struct Machine {
    root: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("secrets-reset-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("data")).unwrap();
        Self { root }
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn entries(&self) -> PathBuf {
        self.data().join("mcp_secrets.json")
    }

    fn save_entries(&self) {
        write(
            &self.entries(),
            &format!("{{\"github/acme\":\"{SEALED}\"}}"),
        );
    }

    fn key(&self) -> PathBuf {
        let home = self.root.join("home");
        if !cfg!(target_os = "macos") {
            return home.join(".config/roger/mcp_secrets.key");
        }
        let data = self.data().canonicalize().unwrap();
        let digest =
            ring::digest::digest(&ring::digest::SHA256, data.as_os_str().as_encoded_bytes());
        let name: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        home.join(format!(".config/roger/keys/{name}.key"))
    }

    fn reset(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_roger-backend"))
            .args(["secrets", "reset", "--data-dir"])
            .arg(self.data())
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .unwrap()
    }

    fn set_aside(&self, folder: &Path, label: &str) -> usize {
        fs::read_dir(folder)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().contains(label)
            })
            .count()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    std::io::Write::write_all(&mut options.open(path).unwrap(), content.as_bytes()).unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// why: a missing key with saved entries would reach the real Keychain on macOS, so every case
/// here has a key file.
#[test]
fn secrets_reset_only_sets_aside_what_cannot_be_opened() {
    let machine = Machine::new();
    let valid_key = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    write(&machine.key(), valid_key);

    let empty = machine.reset();
    assert_eq!(empty.status.code(), Some(1), "{}", stderr(&empty));
    assert!(stderr(&empty).contains("nothing to reset"));

    machine.save_entries();
    fs::set_permissions(machine.key(), fs::Permissions::from_mode(0o644)).unwrap();
    let exposed = machine.reset();
    assert_eq!(exposed.status.code(), Some(1));
    assert!(
        stderr(&exposed).contains("chmod 600"),
        "{}",
        stderr(&exposed)
    );
    assert!(machine.entries().is_file());

    write(&machine.key(), valid_key);
    let unopenable = machine.reset();
    assert!(unopenable.status.success(), "{}", stderr(&unopenable));
    assert!(!machine.entries().exists());
    assert_eq!(machine.set_aside(&machine.data(), ".unreadable-"), 1);
    assert_eq!(fs::read_to_string(machine.key()).unwrap(), valid_key);

    machine.save_entries();
    write(&machine.key(), "damaged");
    let damaged = machine.reset();
    assert!(damaged.status.success(), "{}", stderr(&damaged));
    assert!(!machine.key().exists());
    assert_eq!(machine.set_aside(&machine.data(), ".unreadable-"), 2);
    assert_eq!(
        machine.set_aside(machine.key().parent().unwrap(), ".damaged-"),
        1
    );
    let printed = String::from_utf8_lossy(&damaged.stdout);
    assert!(printed.contains("Restart Roger"), "{printed}");
    assert!(!printed.contains(SEALED), "{printed}");
}
