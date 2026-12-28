use std::env;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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

fn read_i64_env(var: &str) -> Option<i64> {
    env::var(var).ok()?.trim().parse::<i64>().ok()
}

fn read_git_commit_epoch() -> Option<i64> {
    if let Some(epoch) = read_i64_env("ROGER_GIT_COMMIT_EPOCH") {
        return Some(epoch);
    }
    git(&["show", "-s", "--format=%ct", "HEAD"])?
        .trim()
        .parse::<i64>()
        .ok()
}

fn read_build_epoch() -> Option<i64> {
    if let Some(epoch) = read_i64_env("ROGER_BUILD_EPOCH") {
        return Some(epoch);
    }
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok()
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

fn read_git_dirty() -> Option<bool> {
    if let Ok(val) = env::var("ROGER_GIT_DIRTY") {
        if let Some(flag) = parse_bool_flag(&val) {
            return Some(flag);
        }
    }
    let status = git(&["status", "--porcelain", "--untracked-files=no"])?;
    Some(!status.is_empty())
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
    println!("cargo:rerun-if-env-changed=ROGER_GIT_COMMIT_EPOCH");
    println!("cargo:rerun-if-env-changed=ROGER_BUILD_EPOCH");
    println!("cargo:rerun-if-env-changed=ROGER_GIT_DIRTY");

    let profile = env::var("PROFILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if profile.as_deref() == Some("release") {
        if let Some(head_log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
            println!("cargo:rerun-if-changed={head_log}");
        }
    } else {
        println!("cargo:rerun-if-changed=src");
    }

    if let Some(profile) = profile {
        println!("cargo:rustc-env=ROGER_BUILD_PROFILE={profile}");
    }
    if let Some(epoch) = read_build_epoch() {
        println!("cargo:rustc-env=ROGER_BUILD_EPOCH={epoch}");
    }
    if let Some(sha) = read_git_commit() {
        println!("cargo:rustc-env=ROGER_GIT_COMMIT={sha}");
    }
    if let Some(epoch) = read_git_commit_epoch() {
        println!("cargo:rustc-env=ROGER_GIT_COMMIT_EPOCH={epoch}");
    }
    if let Some(dirty) = read_git_dirty() {
        println!(
            "cargo:rustc-env=ROGER_GIT_DIRTY={}",
            if dirty { "true" } else { "false" }
        );
    }
}
