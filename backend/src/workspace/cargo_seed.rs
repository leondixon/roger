use std::path::Path;

#[cfg(not(target_os = "macos"))]
pub async fn seed(_repo_dir: &Path, _worktree_dir: &Path) {}

#[cfg(target_os = "macos")]
pub async fn seed(repo_dir: &Path, worktree_dir: &Path) {
    if let Err(e) = macos::seed(repo_dir, worktree_dir).await {
        eprintln!("[cargo_seed] did not seed {}: {e}", worktree_dir.display());
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use crate::workspace::git_diff::run_git;
    use std::collections::HashSet;
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    const BUDGET: Duration = Duration::from_secs(10);
    const STAGING_DIR: &str = ".roger-seed";
    const MAX_LOCK_COMPONENTS: usize = 4;

    pub async fn seed(repo_dir: &Path, worktree_dir: &Path) -> Result<(), String> {
        let repo_root = run_git(repo_dir, &["rev-parse", "--show-toplevel"]).await?;
        let repo_root = PathBuf::from(repo_root.trim_end_matches('\n'));
        let locks = run_git(
            worktree_dir,
            &["ls-files", "-z", "--", ":(glob)**/Cargo.lock"],
        )
        .await?;

        let mut dirs = Vec::new();
        for lock in locks.split('\0').filter(|l| !l.is_empty()) {
            let lock = Path::new(lock);
            if lock.components().count() > MAX_LOCK_COMPONENTS {
                continue;
            }
            let dir = lock.parent().unwrap_or(Path::new("")).to_path_buf();
            if repo_root.join(&dir).join("target/debug/build").is_dir()
                && is_ignored(worktree_dir, &dir.join("target/CACHEDIR.TAG")).await
                && is_ignored(worktree_dir, &dir.join("target/debug/build/seed")).await
                && is_ignored(
                    worktree_dir,
                    &dir.join("target/debug").join(STAGING_DIR).join("seed"),
                )
                .await
            {
                dirs.push(dir);
            }
        }
        if dirs.is_empty() {
            return Ok(());
        }

        // why: awaited, so no build can start in this worktree while packages are still arriving.
        let worktree_dir = worktree_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + BUDGET;
            for dir in dirs {
                seed_dir(&repo_root.join(&dir), &worktree_dir.join(&dir), deadline)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("seeding task failed: {e}"))?
    }

    async fn is_ignored(worktree_dir: &Path, path: &Path) -> bool {
        let path = path.to_string_lossy();
        run_git(worktree_dir, &["check-ignore", "-q", "--", &path])
            .await
            .is_ok()
    }

    fn seed_dir(source: &Path, dest: &Path, deadline: Instant) -> Result<(), String> {
        let lock = std::fs::read_to_string(dest.join("Cargo.lock"))
            .map_err(|e| format!("read Cargo.lock: {e}"))?;
        let third_party = third_party_packages(&lock);
        let source_target = source.join("target");
        let dest_target = dest.join("target");

        // why: a package cloned while cargo is writing it could look complete without being so.
        let Some(_build_locks) = lock_builds(&source_target.join("debug"))? else {
            eprintln!(
                "[cargo_seed] a build is running in {}, not seeding from it",
                source.display()
            );
            return Ok(());
        };

        let source_build = source_target.join("debug/build");
        let dest_build = dest_target.join("debug/build");
        let staging = dest_target.join("debug").join(STAGING_DIR);
        let entries = std::fs::read_dir(&source_build)
            .map_err(|e| format!("read {}: {e}", source_build.display()))?;
        let mut result = Ok(());
        for entry in entries {
            if Instant::now() >= deadline {
                eprintln!("[cargo_seed] ran out of time, the rest will be compiled");
                break;
            }
            result = entry
                .map_err(|e| format!("read {}: {e}", source_build.display()))
                .and_then(|entry| {
                    let name = entry.file_name();
                    let wanted = name.to_str().is_some_and(|n| third_party.contains(n))
                        && entry.file_type().is_ok_and(|t| t.is_dir());
                    let target = dest_build.join(&name);
                    if !wanted || target.exists() {
                        return Ok(());
                    }
                    for dir in [&dest_build, &staging] {
                        std::fs::create_dir_all(dir)
                            .map_err(|e| format!("create {}: {e}", dir.display()))?;
                    }
                    let staged = staging.join(&name);
                    clone_tree(&entry.path(), &staged)?;
                    std::fs::rename(&staged, &target)
                        .map_err(|e| format!("move into {}: {e}", target.display()))
                });
            if result.is_err() {
                break;
            }
        }
        if staging.exists() {
            if let Err(e) = std::fs::remove_dir_all(&staging) {
                eprintln!("[cargo_seed] could not remove {}: {e}", staging.display());
            }
        }
        result?;

        let tag = source_target.join("CACHEDIR.TAG");
        let dest_tag = dest_target.join("CACHEDIR.TAG");
        if tag.is_file() && dest_target.is_dir() && !dest_tag.exists() {
            std::fs::copy(&tag, &dest_tag).map_err(|e| format!("copy {}: {e}", tag.display()))?;
        }
        Ok(())
    }

    fn lock_builds(debug_dir: &Path) -> Result<Option<Vec<std::fs::File>>, String> {
        let mut held = Vec::new();
        for name in [".cargo-lock", ".cargo-build-lock"] {
            let path = debug_dir.join(name);
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("open {}: {e}", path.display())),
            };
            // SAFETY: the descriptor stays open for as long as `file` lives.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::WouldBlock {
                    return Ok(None);
                }
                return Err(format!("lock {}: {error}", path.display()));
            }
            held.push(file);
        }
        Ok(Some(held))
    }

    fn clone_tree(source: &Path, dest: &Path) -> Result<(), String> {
        let c_path = |p: &Path| {
            CString::new(p.as_os_str().as_bytes()).map_err(|e| format!("path {}: {e}", p.display()))
        };
        let (from, to) = (c_path(source)?, c_path(dest)?);
        // SAFETY: both are NUL-terminated strings that outlive the call.
        if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } != 0 {
            return Err(format!(
                "clone {}: {}",
                source.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    fn third_party_packages(lock: &str) -> HashSet<String> {
        let (mut sourced, mut own) = (HashSet::new(), HashSet::new());
        for block in lock.split("[[package]]").skip(1) {
            let block = block.split("\n[").next().unwrap_or_default();
            let Some(name) = block.lines().find_map(|l| l.strip_prefix("name = ")) else {
                continue;
            };
            let name = name.trim().trim_matches('"').to_string();
            if block.lines().any(|l| l.starts_with("source = ")) {
                sourced.insert(name);
            } else {
                own.insert(name);
            }
        }
        sourced.retain(|name| !own.contains(name));
        sourced
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::workspace::git_diff::create_git_worktree;
        use uuid::Uuid;

        const LOCK: &str = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "serde",
]

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "forked"
version = "0.1.0"
source = "git+https://example.invalid/forked#abc"

[[package]]
name = "twice"
version = "0.1.0"

[[package]]
name = "twice"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

        async fn repo() -> (PathBuf, PathBuf) {
            let tmp = std::env::temp_dir().join(format!("roger-seed-{}", Uuid::new_v4()));
            let repo = tmp.join("repo");
            std::fs::create_dir_all(repo.join("backend")).unwrap();
            std::fs::write(repo.join("backend/Cargo.lock"), LOCK).unwrap();
            std::fs::write(repo.join(".gitignore"), "backend/target/\n").unwrap();
            for args in [
                &["init", "-q", "-b", "main"][..],
                &["config", "user.email", "test@example.invalid"],
                &["config", "user.name", "Test"],
                &["add", "-A"],
                &["commit", "-qm", "init"],
            ] {
                run_git(&repo, args).await.unwrap();
            }
            (tmp, repo)
        }

        fn write(path: &Path, content: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }

        #[test]
        fn only_packages_with_a_source_everywhere_are_third_party() {
            let mut names: Vec<_> = third_party_packages(LOCK).into_iter().collect();
            names.sort();
            assert_eq!(names, ["forked", "serde"]);
        }

        #[tokio::test]
        async fn new_worktree_gets_only_third_party_packages_and_stays_clean() {
            let (tmp, repo) = repo().await;
            let target = repo.join("backend/target");
            for name in ["serde", "forked", "app", "twice", "unlisted"] {
                write(
                    &target.join("debug/build").join(name).join("abc/out/lib"),
                    name,
                );
            }
            write(&target.join("debug/incremental/serde/x"), "x");
            write(&target.join("CACHEDIR.TAG"), "tag");

            let wt = create_git_worktree(&repo, &tmp.join("wts"), "repo", None, Some("seed"))
                .await
                .unwrap();

            let debug = wt.path.join("backend/target/debug");
            let mut seeded: Vec<_> = std::fs::read_dir(debug.join("build"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            seeded.sort();
            assert_eq!(seeded, ["forked", "serde"]);
            assert_eq!(
                std::fs::read_to_string(debug.join("build/serde/abc/out/lib")).unwrap(),
                "serde"
            );
            assert!(!debug.join("incremental").exists());
            assert!(!debug.join(STAGING_DIR).exists());
            assert!(wt.path.join("backend/target/CACHEDIR.TAG").is_file());
            let status = run_git(
                &wt.path,
                &["status", "--porcelain", "--untracked-files=all"],
            )
            .await
            .unwrap();
            assert_eq!(status, "");
            let _ = std::fs::remove_dir_all(&tmp);
        }

        #[tokio::test]
        async fn nothing_is_seeded_without_a_source_target_an_ignore_rule_or_an_idle_build() {
            let (tmp, repo) = repo().await;
            let create = |hint: &'static str| {
                let (repo, root) = (repo.clone(), tmp.join("wts"));
                async move {
                    create_git_worktree(&repo, &root, "repo", None, Some(hint))
                        .await
                        .unwrap()
                        .path
                }
            };

            let no_target = create("no-target").await;
            assert!(!no_target.join("backend/target").exists());

            let debug = repo.join("backend/target/debug");
            write(&debug.join("build/serde/abc/out/lib"), "serde");
            write(&debug.join(".cargo-build-lock"), "");
            let running = std::fs::File::open(debug.join(".cargo-build-lock")).unwrap();
            // SAFETY: the descriptor stays open until `running` is dropped.
            assert_eq!(
                unsafe { libc::flock(running.as_raw_fd(), libc::LOCK_EX) },
                0
            );
            let busy = create("busy").await;
            assert!(!busy.join("backend/target").exists());
            drop(running);

            std::fs::write(repo.join(".gitignore"), "").unwrap();
            run_git(&repo, &["commit", "-qam", "stop ignoring"])
                .await
                .unwrap();
            let not_ignored = create("not-ignored").await;
            assert!(!not_ignored.join("backend/target").exists());
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }
}
