use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const CHUNK_BYTES: usize = 8 * 1024 * 1024;
pub const SHA256_HEADER: &str = "x-sha256";
pub const DATABASE_FILE: &str = "clankers.db";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRef {
    pub project_id: String,
    pub repo_id: String,
    pub github_repo: String,
    pub remote_url: String,
    pub default_branch: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct CheckAsk {
    pub repos: Vec<RepoRef>,
    pub github_tokens: BTreeMap<String, String>,
    pub https_port: u16,
}

impl fmt::Debug for CheckAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckAsk")
            .field("repos", &self.repos)
            .field("https_port", &self.https_port)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReply {
    pub machine_name: String,
    pub free_bytes: u64,
    pub total_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub web_client: bool,
    pub tailscale_name: Option<String>,
    pub https_port_free: bool,
    pub funnel_off: bool,
    #[serde(rename = "keychain_ok")]
    pub secret_store_ok: bool,
    pub hub_service_installed: bool,
    pub unreadable_repos: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkQuery {
    pub offset: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReply {
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartAsk {
    pub name: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct StartReply {
    pub address: String,
    pub token: String,
    pub public_url: Option<String>,
    pub warnings: Vec<String>,
}

impl fmt::Debug for StartReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartReply")
            .field("address", &self.address)
            .field("public_url", &self.public_url)
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}
