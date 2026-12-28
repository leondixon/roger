use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

fn augmented_path_dirs() -> Vec<PathBuf> {
    let mut dirs_out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            dirs_out.push(p);
        }
    };

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            push_unique(dir);
        }
    }

    #[cfg(target_os = "macos")]
    let sys_dirs = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];
    #[cfg(not(target_os = "macos"))]
    let sys_dirs = ["/usr/local/bin", "/usr/bin"];
    for sys_dir in sys_dirs {
        push_unique(PathBuf::from(sys_dir));
    }

    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".local/share/vite-plus/bin",
            ".bun/bin",
            ".volta/bin",
            ".local/bin",
            ".asdf/shims",
            ".mise/shims",
            ".local/share/mise/shims",
            ".cargo/bin",
        ] {
            push_unique(home.join(rel));
        }

        let nvm_dir = home.join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&nvm_dir) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("bin"))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            if let Some(latest) = versions.pop() {
                push_unique(latest);
            }
        }
    }

    dirs_out
}

pub(crate) fn augmented_path_os() -> OsString {
    let dirs = augmented_path_dirs();
    env::join_paths(dirs).unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default())
}

pub(crate) fn find_executable_in_augmented_path(name: &str) -> Option<PathBuf> {
    for dir in augmented_path_dirs() {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}
