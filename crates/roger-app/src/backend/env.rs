use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// why: it is looked up while running, because a path compiled in would show the builder's home
/// folder to everyone who gets the app.
pub fn repo_root(exe: &Path) -> Option<PathBuf> {
    let is_checkout = |dir: &&Path| dir.join("crates/roger-app/Cargo.toml").is_file();
    if let Some(root) = exe.ancestors().find(is_checkout) {
        return Some(root.to_path_buf());
    }
    // why: with a target folder elsewhere only `cargo run` and `cargo test` know the checkout.
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from)?;
    manifest_dir.ancestors().find(is_checkout).map(Path::to_path_buf)
}

pub fn bundle_resources_dir(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent().filter(|dir| dir.ends_with("Contents/MacOS"))?;
    Some(macos_dir.parent()?.join("Resources"))
}

pub fn backend_binary_candidates(exe: &Path, dev_root: Option<&Path>) -> Vec<PathBuf> {
    let sibling = exe.with_file_name("roger-backend");
    if bundle_resources_dir(exe).is_some() {
        return vec![sibling];
    }
    let Some(root) = repo_root(exe) else {
        return vec![sibling];
    };
    let target = root.join("target");
    let debug = target.join("debug/roger-backend");
    let dev_fast = target.join("dev-fast/roger-backend");
    let release = target.join("release/roger-backend");
    let is_dev_fast = exe.parent().is_some_and(|dir| dir.ends_with("dev-fast"));
    if dev_root.is_some() {
        if is_dev_fast {
            vec![sibling, debug, release]
        } else {
            vec![debug, dev_fast, release, sibling]
        }
    } else {
        vec![sibling, release, dev_fast, debug]
    }
}

/// why: apps opened from Finder get a bare `PATH`.
pub fn augmented_path(home: &Path, current: Option<OsString>) -> OsString {
    let mut paths: Vec<PathBuf> = vec![
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        home.join(".cargo/bin"),
        home.join(".local/share/vite-plus/bin"),
        home.join(".bun/bin"),
        home.join(".volta/bin"),
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        home.join(".asdf/shims"),
        home.join(".mise/shims"),
        home.join(".antigravity/bin"),
        home.join(".gemini/antigravity/bin"),
        home.join(".local/share/fnm/aliases/default/bin"),
        home.join("Library/Application Support/fnm/aliases/default/bin"),
    ];
    paths.extend(latest_nvm_bin(home));
    let mut joined = paths
        .iter()
        .map(|p| p.as_os_str())
        .collect::<Vec<_>>()
        .join(":".as_ref());
    if let Some(current) = current.filter(|c| !c.is_empty()) {
        joined.push(":");
        joined.push(current);
    }
    joined
}

fn latest_nvm_bin(home: &Path) -> Option<PathBuf> {
    let versions = std::fs::read_dir(home.join(".nvm/versions/node")).ok()?;
    versions
        .flatten()
        .filter_map(|entry| Some((parse_node_version(entry.file_name().to_str()?)?, entry.path())))
        .max_by_key(|(version, _)| *version)
        .map(|(_, path)| path.join("bin"))
}

fn parse_node_version(name: &str) -> Option<(u32, u32, u32)> {
    let mut parts = name.strip_prefix('v')?.split('.').map(str::parse);
    let version = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_puts_tool_folders_first_and_picks_the_newest_nvm_node() {
        let home = std::env::temp_dir().join(format!("roger_app_nvm_{}", std::process::id()));
        for version in ["v9.11.2", "v22.3.0", "v22.12.1", "v22.12.1-rc.1", "system"] {
            std::fs::create_dir_all(home.join(".nvm/versions/node").join(version)).unwrap();
        }
        let path = augmented_path(&home, Some("/usr/bin:/bin".into()));
        std::fs::remove_dir_all(&home).unwrap();

        let path = path.into_string().unwrap();
        assert!(path.starts_with(&format!(
            "/opt/homebrew/bin:/usr/local/bin:{}:",
            home.join(".cargo/bin").display()
        )));
        assert!(path.ends_with(&format!(
            "{}:/usr/bin:/bin",
            home.join(".nvm/versions/node/v22.12.1/bin").display()
        )));
        let bare = augmented_path(&home, None).into_string().unwrap();
        assert!(!bare.contains(".nvm") && !bare.ends_with(':'));
    }

    #[test]
    fn a_bundled_app_only_uses_the_backend_it_ships_with() {
        let exe = Path::new("/Applications/Roger.app/Contents/MacOS/roger-app");
        assert_eq!(
            bundle_resources_dir(exe),
            Some("/Applications/Roger.app/Contents/Resources".into())
        );
        assert_eq!(
            backend_binary_candidates(exe, None),
            [PathBuf::from(
                "/Applications/Roger.app/Contents/MacOS/roger-backend"
            )]
        );
    }

    #[test]
    fn a_checkout_prefers_the_matching_build_and_dev_mode_the_debug_one() {
        let exe = Path::new("/src/target/release/roger-app");
        assert_eq!(bundle_resources_dir(exe), None);
        assert_eq!(
            backend_binary_candidates(exe, None)[0],
            Path::new("/src/target/release/roger-backend")
        );
        assert!(backend_binary_candidates(exe, Some(Path::new("/src")))[0]
            .ends_with("target/debug/roger-backend"));
        let dev_fast_exe = Path::new("/src/target/dev-fast/roger-app");
        assert_eq!(
            backend_binary_candidates(dev_fast_exe, Some(Path::new("/src")))[0],
            Path::new("/src/target/dev-fast/roger-backend")
        );
    }
}
