use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod clone;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod layout;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub async fn seed(_repo_dir: &Path, _worktree_dir: &Path) {}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub async fn seed(repo_dir: &Path, worktree_dir: &Path) {
    if let Err(e) = imp::seed(repo_dir, worktree_dir).await {
        eprintln!("[cargo_seed] did not seed {}: {e}", worktree_dir.display());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod imp {
    use super::clone::{clone_tree, CloneError};
    use super::layout::{self, Layout};
    use crate::git_diff::run_git;
    use std::collections::HashSet;
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime};

    const BUDGET: Duration = Duration::from_secs(10);
    const STAGING_DIR: &str = ".roger-seed";
    const MAX_LOCK_COMPONENTS: usize = 4;

    pub async fn seed(repo_dir: &Path, worktree_dir: &Path) -> Result<(), String> {
        let worktree_dir = std::fs::canonicalize(worktree_dir)
            .map_err(|e| format!("resolve {}: {e}", worktree_dir.display()))?;
        let sources = source_worktrees(repo_dir, &worktree_dir).await;
        if sources.is_empty() {
            return Ok(());
        }
        let locks = run_git(
            &worktree_dir,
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
            let warm = sources
                .iter()
                .any(|source| source.join(&dir).join("target/debug").is_dir());
            if warm && target_is_ignored(&worktree_dir, &dir).await {
                dirs.push(dir);
            }
        }
        if dirs.is_empty() {
            return Ok(());
        }

        // why: awaited, so no build can start in this worktree while packages are still arriving.
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + BUDGET;
            for dir in dirs {
                seed_dir(&sources, &dir, &worktree_dir, deadline)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("seeding task failed: {e}"))?
    }

    async fn source_worktrees(repo_dir: &Path, worktree_dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        if let Ok(list) = run_git(repo_dir, &["worktree", "list", "--porcelain"]).await {
            let mut bare = false;
            let mut path: Option<PathBuf> = None;
            for line in list.lines().chain(std::iter::once("")) {
                if line.is_empty() {
                    if let Some(path) = path.take().filter(|_| !bare) {
                        found.push(path);
                    }
                    bare = false;
                } else if let Some(rest) = line.strip_prefix("worktree ") {
                    path = Some(PathBuf::from(rest.trim()));
                } else if line == "bare" {
                    bare = true;
                }
            }
        } else if let Ok(root) = run_git(repo_dir, &["rev-parse", "--show-toplevel"]).await {
            found.push(PathBuf::from(root.trim_end_matches('\n')));
        }
        found
            .into_iter()
            .filter_map(|path| std::fs::canonicalize(path).ok())
            .filter(|path| path != worktree_dir)
            .collect()
    }

    async fn target_is_ignored(worktree_dir: &Path, dir: &Path) -> bool {
        let probes = [
            "target/CACHEDIR.TAG".to_string(),
            "target/debug/build/seed".to_string(),
            "target/debug/deps/seed".to_string(),
            "target/debug/.fingerprint/seed".to_string(),
            format!("target/debug/{STAGING_DIR}/seed"),
        ];
        for probe in probes {
            let path = dir.join(probe);
            let path = path.to_string_lossy();
            if run_git(worktree_dir, &["check-ignore", "-q", "--", &path])
                .await
                .is_err()
            {
                return false;
            }
        }
        true
    }

    fn warmth(debug: &Path) -> Option<(SystemTime, Layout)> {
        let layout = layout::detect(debug)?;
        let modified = std::fs::metadata(debug.join(layout::warmth_marker(layout)))
            .and_then(|m| m.modified())
            .ok()?;
        Some((modified, layout))
    }

    fn seed_dir(
        sources: &[PathBuf],
        dir: &Path,
        worktree_dir: &Path,
        deadline: Instant,
    ) -> Result<(), String> {
        let dest = worktree_dir.join(dir);
        let lock = std::fs::read_to_string(dest.join("Cargo.lock"))
            .map_err(|e| format!("read Cargo.lock: {e}"))?;
        let third_party = third_party_packages(&lock);

        let mut ranked: Vec<_> = sources
            .iter()
            .filter_map(|source| {
                let source = source.join(dir);
                let (modified, layout) = warmth(&source.join("target/debug"))?;
                Some((modified, layout, source))
            })
            .collect();
        ranked.sort_by_key(|entry| std::cmp::Reverse(entry.0));

        for (_, layout, source) in ranked {
            let source_target = source.join("target");
            // why: a package cloned while cargo is writing it could look complete without being so.
            let Some(_build_locks) = lock_builds(&source_target.join("debug"))? else {
                eprintln!(
                    "[cargo_seed] a build is running in {}, not seeding from it",
                    source.display()
                );
                continue;
            };
            let started = Instant::now();
            let units = layout::units(&source_target.join("debug"), layout, &third_party)?;
            let seeded = seed_units(&source_target, &dest.join("target"), units, deadline)?;
            eprintln!(
                "[cargo_seed] seeded {seeded} packages from {} in {}ms",
                source.display(),
                started.elapsed().as_millis()
            );
            return Ok(());
        }
        Ok(())
    }

    fn seed_units(
        source_target: &Path,
        dest_target: &Path,
        units: Vec<layout::Unit>,
        deadline: Instant,
    ) -> Result<usize, String> {
        let (source_debug, dest_debug) = (source_target.join("debug"), dest_target.join("debug"));
        let staging = dest_debug.join(STAGING_DIR);
        let result = place_units(&source_debug, &dest_debug, &staging, units, deadline);
        if staging.exists() {
            if let Err(e) = std::fs::remove_dir_all(&staging) {
                eprintln!("[cargo_seed] could not remove {}: {e}", staging.display());
            }
        }
        let seeded = result?;

        let tag = source_target.join("CACHEDIR.TAG");
        let dest_tag = dest_target.join("CACHEDIR.TAG");
        if seeded > 0 && tag.is_file() && !dest_tag.exists() {
            std::fs::copy(&tag, &dest_tag).map_err(|e| format!("copy {}: {e}", tag.display()))?;
        }
        Ok(seeded)
    }

    fn place_units(
        source_debug: &Path,
        dest_debug: &Path,
        staging: &Path,
        units: Vec<layout::Unit>,
        deadline: Instant,
    ) -> Result<usize, String> {
        let (mut seeded, mut staged_count) = (0, 0usize);
        for unit in units {
            if Instant::now() >= deadline {
                eprintln!("[cargo_seed] ran out of time, the rest will be compiled");
                break;
            }
            let mut placed = false;
            for relative in &unit.paths {
                let target = dest_debug.join(relative);
                if target.exists() {
                    continue;
                }
                let parent = target.parent().unwrap_or(dest_debug);
                std::fs::create_dir_all(staging)
                    .map_err(|e| format!("create {}: {e}", staging.display()))?;
                staged_count += 1;
                let staged = staging.join(staged_count.to_string());
                match clone_tree(&source_debug.join(relative), &staged) {
                    Ok(()) => {}
                    Err(CloneError::Unsupported(e)) => {
                        eprintln!("[cargo_seed] filesystem cannot clone files, not seeding: {e}");
                        return Ok(seeded);
                    }
                    Err(CloneError::Failed(e)) => return Err(e),
                }
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create {}: {e}", parent.display()))?;
                std::fs::rename(&staged, &target)
                    .map_err(|e| format!("move into {}: {e}", target.display()))?;
                placed = true;
            }
            seeded += usize::from(placed);
        }
        Ok(seeded)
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
        use crate::git_diff::create_git_worktree;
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

        fn reflinks(dir: &Path) -> bool {
            std::fs::create_dir_all(dir).unwrap();
            let (from, to) = (dir.join("probe-from"), dir.join("probe-to"));
            std::fs::write(&from, "probe").unwrap();
            clone_tree(&from, &to).is_ok()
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
            if !reflinks(&tmp.join("probe")) {
                let _ = std::fs::remove_dir_all(&tmp);
                return;
            }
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
            if !reflinks(&tmp.join("probe")) {
                let _ = std::fs::remove_dir_all(&tmp);
                return;
            }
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
            let rc = unsafe { libc::flock(running.as_raw_fd(), libc::LOCK_EX) };
            assert_eq!(rc, 0);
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

        fn legacy_unit(debug: &Path, package: &str, crate_name: &str, hash: &str) {
            write(
                &debug.join(format!(
                    ".fingerprint/{package}-{hash}/lib-{crate_name}.json"
                )),
                package,
            );
            write(
                &debug.join(format!("deps/lib{crate_name}-{hash}.rlib")),
                package,
            );
            write(
                &debug.join(format!("deps/lib{crate_name}-{hash}.rmeta")),
                package,
            );
            write(&debug.join(format!("deps/{crate_name}-{hash}.d")), package);
        }

        #[tokio::test]
        async fn legacy_layout_is_seeded_from_the_warmest_worktree_keeping_file_times() {
            let (tmp, repo) = repo().await;
            if !reflinks(&tmp.join("probe")) {
                let _ = std::fs::remove_dir_all(&tmp);
                return;
            }
            let wts = tmp.join("wts");
            let sibling = create_git_worktree(&repo, &wts, "repo", None, Some("sibling"))
                .await
                .unwrap()
                .path;

            let stale = repo.join("backend/target/debug");
            legacy_unit(&stale, "serde", "serde", "aaaaaaaaaaaaaaaa");
            let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
            std::fs::File::open(stale.join(".fingerprint"))
                .unwrap()
                .set_modified(hour_ago)
                .unwrap();

            let warm = sibling.join("backend/target/debug");
            legacy_unit(&warm, "serde", "serde", "bbbbbbbbbbbbbbbb");
            legacy_unit(&warm, "forked", "forked", "cccccccccccccccc");
            legacy_unit(&warm, "app", "app", "dddddddddddddddd");
            legacy_unit(&warm, "twice", "twice", "eeeeeeeeeeeeeeee");
            legacy_unit(&warm, "serde-json", "serde_json", "ffffffffffffffff");
            write(
                &warm.join("build/serde-bbbbbbbbbbbbbbbb/out/generated"),
                "serde",
            );
            write(&warm.join("incremental/app/x"), "x");
            let old = std::time::SystemTime::now() - Duration::from_secs(7200);
            std::fs::File::options()
                .write(true)
                .open(warm.join("deps/libserde-bbbbbbbbbbbbbbbb.rlib"))
                .unwrap()
                .set_modified(old)
                .unwrap();

            let wt = create_git_worktree(&repo, &wts, "repo", None, Some("legacy"))
                .await
                .unwrap();

            let debug = wt.path.join("backend/target/debug");
            let mut fingerprints: Vec<_> = std::fs::read_dir(debug.join(".fingerprint"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            fingerprints.sort();
            assert_eq!(
                fingerprints,
                ["forked-cccccccccccccccc", "serde-bbbbbbbbbbbbbbbb"]
            );
            for file in [
                "deps/libserde-bbbbbbbbbbbbbbbb.rlib",
                "deps/libserde-bbbbbbbbbbbbbbbb.rmeta",
                "deps/serde-bbbbbbbbbbbbbbbb.d",
                "deps/libforked-cccccccccccccccc.rlib",
                "build/serde-bbbbbbbbbbbbbbbb/out/generated",
            ] {
                assert!(debug.join(file).is_file(), "{file}");
            }
            assert!(!debug
                .join("deps/libserde_json-ffffffffffffffff.rlib")
                .exists());
            assert!(!debug.join("deps/libapp-dddddddddddddddd.rlib").exists());
            assert!(!debug.join("incremental").exists());
            assert!(!debug.join(STAGING_DIR).exists());
            let seeded = std::fs::metadata(debug.join("deps/libserde-bbbbbbbbbbbbbbbb.rlib"))
                .unwrap()
                .modified()
                .unwrap();
            assert_eq!(seeded, old);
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
        async fn without_reflinks_the_new_worktree_is_left_cold() {
            let (tmp, repo) = repo().await;
            if reflinks(&tmp.join("probe")) {
                let _ = std::fs::remove_dir_all(&tmp);
                return;
            }
            legacy_unit(
                &repo.join("backend/target/debug"),
                "serde",
                "serde",
                "aaaaaaaaaaaaaaaa",
            );
            let wt = create_git_worktree(&repo, &tmp.join("wts"), "repo", None, Some("cold"))
                .await
                .unwrap();
            let debug = wt.path.join("backend/target/debug");
            assert!(!debug.join("deps").exists());
            assert!(!debug.join(".fingerprint/serde-aaaaaaaaaaaaaaaa").exists());
            assert!(!debug.join(STAGING_DIR).exists());
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }
}
