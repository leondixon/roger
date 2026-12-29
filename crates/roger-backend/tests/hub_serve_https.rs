#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use uuid::Uuid;

const WARNING: &str = "Warning: no web client found";

fn serve_https(root: &Path, backend: &Path) -> Output {
    Command::new(backend)
        .args(["hub", "serve-https", "--config"])
        .arg(root.join("config.json"))
        .env("HOME", root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env_remove("ROGER_WEB_DIR")
        .output()
        .unwrap()
}

fn bundle_with_fake_tailscale() -> (PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("serve-https-{}", Uuid::new_v4()));
    let contents = root.join("Roger.app/Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    let backend = contents.join("MacOS/roger-backend");
    let built = env!("CARGO_BIN_EXE_roger-backend");
    if fs::hard_link(built, &backend).is_err() {
        fs::copy(built, &backend).unwrap();
    }

    let tailscale = root.join("tailscale");
    fs::write(
        &tailscale,
        "#!/bin/sh\ncase \"$1\" in\n  status) echo '{\"Self\":{\"DNSName\":\"mac.example.ts.net.\"}}' ;;\nesac\n",
    )
    .unwrap();
    fs::set_permissions(&tailscale, fs::Permissions::from_mode(0o755)).unwrap();

    let config = serde_json::json!({
        "name": "hub",
        "bind_ip": "127.0.0.1",
        "port": 47999,
        "data_dir": root.join("data"),
        "token_path": root.join("token"),
    });
    fs::write(root.join("config.json"), config.to_string()).unwrap();
    (root, backend)
}

#[test]
fn serve_https_warns_only_when_the_web_client_is_missing() {
    let (root, backend) = bundle_with_fake_tailscale();

    let without = serve_https(&root, &backend);
    let stderr = String::from_utf8_lossy(&without.stderr);
    assert!(without.status.success(), "{stderr}");
    assert!(stderr.contains(WARNING), "{stderr}");
    assert!(stderr.contains("Resources/web"), "{stderr}");

    fs::create_dir_all(root.join("Roger.app/Contents/Resources/web")).unwrap();
    let with = serve_https(&root, &backend);
    let stderr = String::from_utf8_lossy(&with.stderr);
    assert!(with.status.success(), "{stderr}");
    assert!(!stderr.contains(WARNING), "{stderr}");
    assert!(String::from_utf8_lossy(&with.stdout).contains("https://mac.example.ts.net/m/"));

    let _ = fs::remove_dir_all(root);
}
