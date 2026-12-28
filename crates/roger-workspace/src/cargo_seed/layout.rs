use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    PerPackage,
    Legacy,
}

pub struct Unit {
    pub paths: Vec<PathBuf>,
}

pub fn detect(debug: &Path) -> Option<Layout> {
    if debug.join(".fingerprint").is_dir() && debug.join("deps").is_dir() {
        Some(Layout::Legacy)
    } else if debug.join("build").is_dir() {
        Some(Layout::PerPackage)
    } else {
        None
    }
}

pub fn warmth_marker(layout: Layout) -> &'static str {
    match layout {
        Layout::PerPackage => "build",
        Layout::Legacy => ".fingerprint",
    }
}

pub fn units(
    debug: &Path,
    layout: Layout,
    third_party: &HashSet<String>,
) -> Result<Vec<Unit>, String> {
    match layout {
        Layout::PerPackage => per_package(debug, third_party),
        Layout::Legacy => legacy(debug, third_party),
    }
}

fn read_names(dir: &Path) -> Result<Vec<OsString>, String> {
    std::fs::read_dir(dir)
        .map_err(|e| format!("read {}: {e}", dir.display()))?
        .map(|entry| {
            entry
                .map(|e| e.file_name())
                .map_err(|e| format!("read {}: {e}", dir.display()))
        })
        .collect()
}

fn per_package(debug: &Path, third_party: &HashSet<String>) -> Result<Vec<Unit>, String> {
    let build = debug.join("build");
    let mut units = Vec::new();
    for name in read_names(&build)? {
        let wanted =
            name.to_str().is_some_and(|n| third_party.contains(n)) && build.join(&name).is_dir();
        if wanted {
            units.push(Unit {
                paths: vec![Path::new("build").join(name)],
            });
        }
    }
    Ok(units)
}

fn split_hash(name: &str) -> Option<(&str, &str)> {
    let (package, hash) = name.rsplit_once('-')?;
    let is_hash = hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash.then_some((package, hash))
}

fn legacy(debug: &Path, third_party: &HashSet<String>) -> Result<Vec<Unit>, String> {
    let mut deps_by_hash: HashMap<String, Vec<OsString>> = HashMap::new();
    for name in read_names(&debug.join("deps"))? {
        let Some(text) = name.to_str() else { continue };
        let stem = text.split('.').next().unwrap_or(text);
        if let Some((_, hash)) = split_hash(stem) {
            deps_by_hash.entry(hash.to_string()).or_default().push(name);
        }
    }

    let mut units = Vec::new();
    for name in read_names(&debug.join(".fingerprint"))? {
        let Some((package, hash)) = name.to_str().and_then(split_hash) else {
            continue;
        };
        if !third_party.contains(package) {
            continue;
        }
        let mut paths: Vec<PathBuf> = deps_by_hash
            .get(hash)
            .into_iter()
            .flatten()
            .map(|file| Path::new("deps").join(file))
            .collect();
        let build_dir = Path::new("build").join(format!("{package}-{hash}"));
        if debug.join(&build_dir).is_dir() {
            paths.push(build_dir);
        }
        paths.push(Path::new(".fingerprint").join(&name));
        units.push(Unit { paths });
    }
    Ok(units)
}
