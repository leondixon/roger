//! The real `claude`, `node` and Claude ACP adapter a sandbox borrows from this machine.

use super::profile::Readable;
use crate::integrations::external::find_executable_in_augmented_path;
use crate::models::AppSettings;
use crate::runtime::providers;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::process::Command;

const ADAPTER: &str = "@agentclientprotocol/claude-agent-acp";
const NODE_TIMEOUT: Duration = Duration::from_secs(10);

pub struct AgentTools {
    pub claude: Option<PathBuf>,
    pub node: Option<PathBuf>,
    /// The adapter's `dist/index.js`.
    pub adapter: Option<PathBuf>,
}

impl AgentTools {
    pub async fn discover(home: &Path, settings: &AppSettings) -> Self {
        Self {
            claude: providers::resolve_claude_cli(settings).and_then(|p| p.canonicalize().ok()),
            node: resolve_node().await,
            adapter: find_adapter(home),
        }
    }

    pub fn model_available(&self) -> bool {
        self.claude.is_some() && self.node.is_some() && self.adapter.is_some()
    }

    /// What must stay readable although it may sit in the home folder.
    pub fn readable(&self, home: &Path) -> Vec<Readable> {
        let mut readable = Vec::new();
        if let Some(claude) = &self.claude {
            // An npm install is a package rather than one binary.
            let package = claude
                .ancestors()
                .find(|dir| dir.ends_with("node_modules/@anthropic-ai/claude-code"));
            readable.push(match package {
                Some(dir) => Readable::Folder(dir.to_path_buf()),
                None => Readable::File(claude.clone()),
            });
        }
        if let Some(node) = &self.node {
            readable.push(Readable::File(node.clone()));
            if let Some(dir) = node_install_dir(node, home) {
                readable.push(Readable::Folder(dir));
            }
        }
        // `<node_modules>/@agentclientprotocol/claude-agent-acp/dist/index.js`; the adapter's
        // dependencies sit beside it.
        if let Some(node_modules) = self.adapter.as_deref().and_then(|p| p.ancestors().nth(4)) {
            readable.push(Readable::Folder(node_modules.to_path_buf()));
        }
        readable
    }
}

/// `node` on the path is often a version manager's shim that needs the user's home to work, so ask
/// it which binary it really runs.
async fn resolve_node() -> Option<PathBuf> {
    let shim = find_executable_in_augmented_path("node")?;
    let mut command = Command::new(shim);
    command.args(["-p", "process.execPath"]).kill_on_drop(true);
    let output = tokio::time::timeout(NODE_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()
        .filter(|output| output.status.success())?;
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
        .canonicalize()
        .ok()
}

/// The whole installation, so long as it is clearly only node's: a lone binary in somewhere like
/// `~/bin` must not open the home folder.
fn node_install_dir(node: &Path, home: &Path) -> Option<PathBuf> {
    let dir = node.parent()?.parent()?;
    let below_home = dir.strip_prefix(home).ok()?;
    (below_home.components().count() >= 2 && dir.join("include/node").is_dir())
        .then(|| dir.to_path_buf())
}

fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn version_of(package: &Path) -> Option<(Vec<u64>, SystemTime)> {
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(package.join("package.json")).ok()?).ok()?;
    let version = manifest["version"]
        .as_str()?
        .split(['.', '-', '+'])
        .map_while(|part| part.parse().ok())
        .collect();
    let modified = std::fs::metadata(package).ok()?.modified().ok()?;
    Some((version, modified))
}

/// The newest copy that `bunx` or `npx` has already downloaded.
fn find_adapter(home: &Path) -> Option<PathBuf> {
    let bun_packages = children(&home.join(".bun/install/cache"))
        .into_iter()
        .filter(|dir| {
            dir.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".bunx-"))
        })
        .flat_map(|dir| children(&dir.join("@agentclientprotocol")))
        .filter(|dir| {
            dir.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("claude-agent-acp@"))
        })
        .map(|dir| dir.join("node_modules").join(ADAPTER));
    let npm_packages = children(&home.join(".npm/_npx"))
        .into_iter()
        .map(|dir| dir.join("node_modules").join(ADAPTER));
    bun_packages
        .chain(npm_packages)
        .filter(|package| package.join("dist/index.js").is_file())
        .filter_map(|package| Some((version_of(&package)?, package)))
        .max()
        .and_then(|(_, package)| package.join("dist/index.js").canonicalize().ok())
}
