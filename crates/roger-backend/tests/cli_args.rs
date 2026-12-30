#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("roger-cli-{tag}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn backend_cmd(home: &PathBuf, data_dir: &PathBuf) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_roger-backend"));
    cmd.env("HOME", home)
        .env("ROGER_DATA_DIR", data_dir)
        .env_remove("ROGER_AUTH_TOKEN")
        .env_remove("ROGER_HUB_TOKEN");
    cmd
}

#[test]
fn version_help_and_unknown_args_exit_before_opening_data_dir() {
    let root = temp_dir("top-level");
    let home = root.join("home");
    let untouched = root.join("must-not-be-created");
    fs::create_dir_all(&home).unwrap();

    let version_out = backend_cmd(&home, &untouched)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(version_out.status.code(), Some(0));
    let version_stdout = String::from_utf8_lossy(&version_out.stdout);
    assert!(version_stdout.contains(env!("CARGO_PKG_VERSION")));
    if let Some(commit) = option_env!("ROGER_GIT_COMMIT") {
        assert!(version_stdout.contains(commit.trim()), "{version_stdout}");
    }
    assert!(!untouched.exists());

    let help_out = backend_cmd(&home, &untouched)
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(help_out.status.code(), Some(0));
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    assert!(help_stdout.contains("roger-backend"));
    assert!(help_stdout.contains("hub"));
    assert!(help_stdout.contains("worker"));
    assert!(!untouched.exists());

    let unknown_out = backend_cmd(&home, &untouched)
        .arg("--definitely-unknown")
        .output()
        .unwrap();
    assert_eq!(unknown_out.status.code(), Some(2));
    let unknown_stderr = String::from_utf8_lossy(&unknown_out.stderr);
    assert!(unknown_stderr.contains("--definitely-unknown"));
    assert!(!untouched.exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn hub_cli_init_status_and_install_print_work_end_to_end() {
    let root = temp_dir("hub-e2e");
    let home = root.join("home");
    let untouched = root.join("unused-default-data");
    let hub_data = root.join("hub-data");
    let hub_cfg_dir = root.join("hub-cfg");
    fs::create_dir_all(&home).unwrap();

    let missing_data = backend_cmd(&home, &untouched)
        .args(["hub", "init", "--bind", "100.64.1.2"])
        .output()
        .unwrap();
    assert_eq!(missing_data.status.code(), Some(2));
    assert!(!untouched.exists());

    let init_out = backend_cmd(&home, &untouched)
        .args([
            "hub",
            "init",
            "--data-dir",
            hub_data.to_str().unwrap(),
            "--config-dir",
            hub_cfg_dir.to_str().unwrap(),
            "--bind",
            "100.64.1.2",
            "--name",
            "Test Hub",
        ])
        .output()
        .unwrap();
    assert_eq!(init_out.status.code(), Some(0));
    let token = fs::read_to_string(hub_cfg_dir.join("token")).unwrap();
    assert!(token.starts_with("rgh_"));
    let init_stdout = String::from_utf8_lossy(&init_out.stdout);
    assert!(!init_stdout.contains(&token));
    assert!(!untouched.exists());

    let cfg_path = hub_cfg_dir.join("config.json");
    let status_out = backend_cmd(&home, &untouched)
        .args(["hub", "status", "--config", cfg_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(status_out.status.code(), Some(0));
    let status_stdout = String::from_utf8_lossy(&status_out.stdout);
    assert!(status_stdout.contains("Test Hub"));
    assert!(status_stdout.contains("100.64.1.2:47820"));
    assert!(!status_stdout.contains(&token));

    let print_out = backend_cmd(&home, &untouched)
        .args([
            "hub",
            "install",
            "--print",
            "--config",
            cfg_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(print_out.status.code(), Some(0));
    let service = String::from_utf8_lossy(&print_out.stdout);
    let expected: &[&str] = if cfg!(target_os = "macos") {
        &[
            "<string>com.roger.hub</string>",
            "<key>KeepAlive</key>",
            "<key>RunAtLoad</key>",
        ]
    } else {
        &[
            "Description=Roger hub",
            " hub serve --config ",
            "Restart=on-failure",
            "RestartForceExitStatus=75",
            "WantedBy=default.target",
        ]
    };
    for line in expected {
        assert!(service.contains(line), "missing {line} in {service}");
    }
    assert!(!service.contains(&token));

    let _ = fs::remove_dir_all(&root);
}
