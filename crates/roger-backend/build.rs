use std::env;
use std::process::Command;

fn valid_commit_hash(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() >= 7 && trimmed.len() <= 40 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn read_git_commit() -> Option<String> {
    for var in ["ROGER_GIT_COMMIT", "GIT_COMMIT"] {
        if let Ok(val) = env::var(var) {
            if let Some(sha) = valid_commit_hash(&val) {
                return Some(sha);
            }
        }
    }
    valid_commit_hash(&git(&["rev-parse", "--short=12", "HEAD"])?)
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ROGER_GIT_COMMIT");
    println!("cargo:rerun-if-env-changed=GIT_COMMIT");

    // why: naming the commit rebuilds the backend after every commit, too slow for debug builds.
    if env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    if let Some(head_log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={head_log}");
    }
    if let Some(sha) = read_git_commit() {
        println!("cargo:rustc-env=ROGER_GIT_COMMIT={sha}");
    }
}
