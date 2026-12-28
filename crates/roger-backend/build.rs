use std::env;
use std::path::PathBuf;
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

fn workspace_root() -> PathBuf {
    PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../..")
}

fn input_paths() -> Vec<String> {
    include_str!("build-inputs.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn git_in_root(args: &[&str], inputs: &[String]) -> Option<String> {
    let root = workspace_root();
    let root = root.to_string_lossy();
    let mut full = vec!["-C", root.as_ref()];
    full.extend_from_slice(args);
    full.push("--");
    full.extend(inputs.iter().map(String::as_str));
    git(&full)
}

fn last_input_commit(inputs: &[String]) -> Option<(String, i64)> {
    let line = git_in_root(&["log", "-1", "--format=%H %ct"], inputs)?;
    let (sha, epoch) = line.split_once(' ')?;
    let sha = valid_commit_hash(sha)?;
    Some((sha[..sha.len().min(12)].to_string(), epoch.trim().parse().ok()?))
}

fn read_i64_env(var: &str) -> Option<i64> {
    env::var(var).ok()?.trim().parse::<i64>().ok()
}

fn wall_clock_epoch() -> Option<i64> {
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

fn read_git_dirty(inputs: &[String]) -> Option<bool> {
    if let Ok(val) = env::var("ROGER_GIT_DIRTY") {
        if let Some(flag) = parse_bool_flag(&val) {
            return Some(flag);
        }
    }
    let status = git_in_root(&["status", "--porcelain", "--untracked-files=no"], inputs)?;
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

fn env_commit() -> Option<String> {
    ["ROGER_GIT_COMMIT", "GIT_COMMIT"]
        .iter()
        .find_map(|var| valid_commit_hash(&env::var(var).ok()?))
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

    let inputs = input_paths();
    let root = workspace_root();
    for path in &inputs {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }

    let dirty = read_git_dirty(&inputs);
    if profile.as_deref() == Some("release") && dirty != Some(false) {
        if let Some(head_log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
            println!("cargo:rerun-if-changed={head_log}");
        }
    }

    let input_commit = last_input_commit(&inputs);
    let commit = env_commit().or_else(|| input_commit.as_ref().map(|(sha, _)| sha.clone()));
    let commit_epoch =
        read_i64_env("ROGER_GIT_COMMIT_EPOCH").or_else(|| input_commit.as_ref().map(|(_, e)| *e));
    let build_epoch = read_i64_env("ROGER_BUILD_EPOCH").or_else(|| {
        if dirty == Some(true) {
            wall_clock_epoch()
        } else {
            commit_epoch.or_else(wall_clock_epoch)
        }
    });

    if let Some(profile) = profile {
        println!("cargo:rustc-env=ROGER_BUILD_PROFILE={profile}");
    }
    if let Some(epoch) = build_epoch {
        println!("cargo:rustc-env=ROGER_BUILD_EPOCH={epoch}");
    }
    if let Some(sha) = commit {
        println!("cargo:rustc-env=ROGER_GIT_COMMIT={sha}");
    }
    if let Some(epoch) = commit_epoch {
        println!("cargo:rustc-env=ROGER_GIT_COMMIT_EPOCH={epoch}");
    }
    if let Some(dirty) = dirty {
        println!(
            "cargo:rustc-env=ROGER_GIT_DIRTY={}",
            if dirty { "true" } else { "false" }
        );
    }
}
