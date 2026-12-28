use std::collections::BTreeSet;
use std::process::Command;

fn listed_crates() -> BTreeSet<String> {
    include_str!("../build-inputs.txt")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("crates/"))
        .filter_map(|rest| rest.split('/').next())
        .map(str::to_string)
        .collect()
}

fn dependency_crates() -> BTreeSet<String> {
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--offline",
            "-p",
            "roger-backend",
            "-e",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf8 cargo tree output")
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| name.starts_with("roger-"))
        .map(str::to_string)
        .collect()
}

#[test]
fn build_inputs_cover_every_roger_dependency() {
    assert_eq!(
        listed_crates(),
        dependency_crates(),
        "crates/roger-backend/build-inputs.txt must list roger-backend and each roger-* crate it depends on"
    );
}
