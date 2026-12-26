use roger_protocol::RuntimeDiscoveryManifest;
use std::path::{Path, PathBuf};

/// Default location of Roger's `runtime.json` discovery file.
pub fn default_runtime_manifest_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("ROGER_RUNTIME_MANIFEST") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    if let Some(data_dir) = std::env::var_os("ROGER_DATA_DIR") {
        let p = PathBuf::from(data_dir);
        if !p.as_os_str().is_empty() {
            return Some(p.join("runtime.json"));
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    #[cfg(target_os = "macos")]
    {
        Some(home.join("Library/Application Support/Clankers/runtime.json"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(home.join(".local/share/Clankers/runtime.json"))
    }
}

/// Reads and parses a `runtime.json` discovery manifest if present.
pub fn discover_runtime_manifest(explicit_path: Option<&Path>) -> Option<RuntimeDiscoveryManifest> {
    let path = explicit_path
        .map(PathBuf::from)
        .or_else(default_runtime_manifest_path)?;
    let raw = std::fs::read_to_string(path).ok()?;
    let manifest: RuntimeDiscoveryManifest = serde_json::from_str(&raw).ok()?;
    if manifest.url.trim().is_empty() && manifest.port == 0 {
        return None;
    }
    Some(manifest)
}
