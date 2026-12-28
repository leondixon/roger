use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TargetBuildEntry {
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuildsManifest {
    #[serde(default)]
    pub built_with: String,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetBuildEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTargetBuild {
    pub target: String,
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

pub fn current_target_triple() -> &'static str {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        ("aarch64", "macos") => "aarch64-apple-darwin",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64", "windows") => "aarch64-pc-windows-msvc",
        _ => "unknown",
    }
}

pub fn infer_target_triple(os: Option<&str>, arch: Option<&str>) -> Option<String> {
    let os = os?.trim().to_ascii_lowercase();
    let arch = arch?.trim().to_ascii_lowercase();
    let triple = match (arch.as_str(), os.as_str()) {
        ("x86_64" | "amd64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64" | "arm64", "linux") => "aarch64-unknown-linux-gnu",
        ("aarch64" | "arm64", "macos" | "darwin") => "aarch64-apple-darwin",
        ("x86_64" | "amd64", "macos" | "darwin") => "x86_64-apple-darwin",
        ("x86_64" | "amd64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64" | "arm64", "windows") => "aarch64-pc-windows-msvc",
        _ => return None,
    };
    Some(triple.to_string())
}

pub fn candidate_backends_dirs(exe: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe_dir) = exe.parent() {
        if let Some(contents_dir) = exe_dir.parent() {
            dirs.push(contents_dir.join("Resources").join("backends"));
        }
        dirs.push(exe_dir.join("backends"));
    }
    dirs
}

pub fn load_manifest_for_exe(exe: &Path) -> Option<(PathBuf, BuildsManifest)> {
    for dir in candidate_backends_dirs(exe) {
        let manifest_path = dir.join("builds.json");
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        if let Ok(manifest) = serde_json::from_str::<BuildsManifest>(&raw) {
            return Some((dir, manifest));
        }
    }
    None
}

pub fn find_target_build_for_exe(
    exe: &Path,
    hub_build_id: Option<&str>,
    target: &str,
) -> Option<ResolvedTargetBuild> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let (backends_dir, manifest) = load_manifest_for_exe(exe)?;
    let built_with = manifest.built_with.trim();
    if !built_with.is_empty() && hub_build_id != Some(built_with) {
        return None;
    }
    let entry = manifest.targets.get(target)?;
    let sha256 = entry.sha256.trim();
    if sha256.is_empty() {
        return None;
    }
    let binary_path = backends_dir.join(target).join("roger-backend");
    if !binary_path.is_file() {
        return None;
    }
    Some(ResolvedTargetBuild {
        target: target.to_string(),
        path: binary_path,
        sha256: sha256.to_string(),
        size: entry.size,
    })
}

pub fn find_target_build(target: &str) -> Option<ResolvedTargetBuild> {
    let exe = std::env::current_exe().ok()?;
    find_target_build_for_exe(&exe, super::self_update::build_id(), target)
}

pub fn read_target_build_from(resolved: &ResolvedTargetBuild) -> Result<(Vec<u8>, String), String> {
    let bytes = fs::read(&resolved.path).map_err(|e| {
        format!(
            "Cannot read bundled build for {} at {}: {e}",
            resolved.target,
            resolved.path.display()
        )
    })?;
    let actual = super::self_update::fingerprint(&bytes);
    if actual != resolved.sha256 {
        return Err(format!(
            "Bundled build for {} failed checksum verification.",
            resolved.target
        ));
    }
    Ok((bytes, actual))
}

pub fn read_target_build(target: &str) -> Result<(Vec<u8>, String), String> {
    let resolved = find_target_build(target)
        .ok_or_else(|| format!("This Roger has no build for {target}."))?;
    read_target_build_from(&resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::self_update::fingerprint;

    fn write_manifest_and_binary(
        backends_dir: &Path,
        built_with: &str,
        target: &str,
        bytes: &[u8],
        manifest_sha: Option<&str>,
    ) {
        let bin_dir = backends_dir.join(target);
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join("roger-backend"), bytes).unwrap();
        let sha = manifest_sha
            .map(str::to_string)
            .unwrap_or_else(|| fingerprint(bytes));
        let mut targets = BTreeMap::new();
        targets.insert(
            target.to_string(),
            TargetBuildEntry {
                sha256: sha,
                size: bytes.len() as u64,
            },
        );
        let manifest = BuildsManifest {
            built_with: built_with.to_string(),
            commit: Some("a522432".to_string()),
            targets,
        };
        let raw = serde_json::to_string_pretty(&manifest).unwrap();
        fs::write(backends_dir.join("builds.json"), raw).unwrap();
    }

    #[test]
    fn discovers_app_bundle_resources_layout_and_verifies_sha256() {
        let root = std::env::temp_dir().join(format!("roger-builds-app-{}", uuid::Uuid::new_v4()));
        let exe = root
            .join("Roger.app")
            .join("Contents")
            .join("MacOS")
            .join("roger-backend");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"mac-binary").unwrap();

        let backends_dir = root
            .join("Roger.app")
            .join("Contents")
            .join("Resources")
            .join("backends");
        let linux_bytes = b"elf-linux-x86-binary";
        let hub_sha = fingerprint(b"mac-binary");
        write_manifest_and_binary(
            &backends_dir,
            &hub_sha,
            "x86_64-unknown-linux-gnu",
            linux_bytes,
            None,
        );

        let (found_dir, manifest) = load_manifest_for_exe(&exe).unwrap();
        assert_eq!(found_dir, backends_dir);
        assert_eq!(manifest.commit.as_deref(), Some("a522432"));

        let resolved =
            find_target_build_for_exe(&exe, Some(&hub_sha), "x86_64-unknown-linux-gnu").unwrap();
        assert_eq!(resolved.sha256, fingerprint(linux_bytes));
        assert_eq!(resolved.size, linux_bytes.len() as u64);

        let (read_bytes, read_sha) = read_target_build_from(&resolved).unwrap();
        assert_eq!(read_bytes, linux_bytes);
        assert_eq!(read_sha, fingerprint(linux_bytes));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_dev_cargo_layout_and_rejects_stale_built_with() {
        let root = std::env::temp_dir().join(format!("roger-builds-dev-{}", uuid::Uuid::new_v4()));
        let exe = root.join("target").join("debug").join("roger-backend");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"mac-dev-binary").unwrap();

        let backends_dir = root.join("target").join("debug").join("backends");
        let linux_bytes = b"elf-linux-arm64-binary";
        write_manifest_and_binary(
            &backends_dir,
            "older-hub-sha",
            "aarch64-unknown-linux-gnu",
            linux_bytes,
            None,
        );

        assert!(
            find_target_build_for_exe(&exe, Some("newer-hub-sha"), "aarch64-unknown-linux-gnu")
                .is_none()
        );
        assert!(
            find_target_build_for_exe(&exe, None, "aarch64-unknown-linux-gnu").is_none()
        );
        let resolved =
            find_target_build_for_exe(&exe, Some("older-hub-sha"), "aarch64-unknown-linux-gnu")
                .unwrap();
        assert_eq!(resolved.path, backends_dir.join("aarch64-unknown-linux-gnu").join("roger-backend"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_tampered_binary_on_read() {
        let root =
            std::env::temp_dir().join(format!("roger-builds-tamper-{}", uuid::Uuid::new_v4()));
        let exe = root.join("roger-backend");
        fs::create_dir_all(&root).unwrap();
        fs::write(&exe, b"mac").unwrap();

        let backends_dir = root.join("backends");
        write_manifest_and_binary(
            &backends_dir,
            "",
            "x86_64-unknown-linux-gnu",
            b"actual-bytes",
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
        );

        let resolved =
            find_target_build_for_exe(&exe, Some("any"), "x86_64-unknown-linux-gnu").unwrap();
        let err = read_target_build_from(&resolved).unwrap_err();
        assert!(err.contains("checksum"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn infers_target_triple_from_os_and_arch() {
        assert_eq!(
            infer_target_triple(Some("linux"), Some("x86_64")).as_deref(),
            Some("x86_64-unknown-linux-gnu")
        );
        assert_eq!(
            infer_target_triple(Some("linux"), Some("aarch64")).as_deref(),
            Some("aarch64-unknown-linux-gnu")
        );
        assert_eq!(
            infer_target_triple(Some("macos"), Some("arm64")).as_deref(),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(infer_target_triple(Some("linux"), None), None);
        assert_eq!(infer_target_triple(Some("freebsd"), Some("x86_64")), None);
    }
}
