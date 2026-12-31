use serde::{Deserialize, Serialize};

pub const DEVICE_TOKEN_PREFIX: &str = "rgd_";
pub const DEVICE_COOKIE_NAME: &str = "roger_device";
pub const PAIRING_CODE_TTL_SECS: u64 = 300;
pub const PAIRING_CODE_MAX_ATTEMPTS: u32 = 5;
pub const DEVICE_FORBIDDEN: &str = "Forbidden: paired devices cannot access";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeviceScope {
    #[default]
    Mobile,
    Member,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub scope: DeviceScope,
    pub created_at: i64,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
    #[serde(default)]
    pub revoked_at: Option<i64>,
    #[serde(default)]
    pub machine_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DevicesResponse {
    pub devices: Vec<DeviceView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingCodeResponse {
    pub code: String,
    pub expires_at: i64,
    pub install_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairDeviceRequest {
    pub code: String,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairDeviceResponse {
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinHubRequest {
    pub code: String,
    pub device_name: String,
    pub machine_id: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinHubResponse {
    pub device_id: String,
    pub token: String,
}

impl std::fmt::Debug for JoinHubResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinHubResponse")
            .field("device_id", &self.device_id)
            .field("token", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinSyncHubRequest {
    pub address: String,
    pub code: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinSyncHubResponse {
    pub token: String,
    pub status: crate::SyncStatus,
}

impl std::fmt::Debug for JoinSyncHubResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinSyncHubResponse")
            .field("token", &"[redacted]")
            .field("status", &self.status)
            .finish()
    }
}

pub fn looks_like_pairing_code(raw: &str) -> bool {
    let kept: Vec<char> = raw.trim().chars().filter(|c| *c != '-' && *c != ' ').collect();
    kept.len() == 8 && kept.iter().all(|c| c.is_ascii_alphanumeric())
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn device_route_allowed(method: &str, path: &str) -> bool {
    if under(path, "/mcp")
        || under(path, "/api/mcp")
        || under(path, "/api/vault")
        || under(path, "/api/workers")
        || under(path, "/api/sync")
        || under(path, "/api/dev")
    {
        return false;
    }
    if under(path, "/api/devices") {
        return method == "GET" && path == "/api/devices/me";
    }
    if under(path, "/api/hub/devices") {
        return false;
    }
    if under(path, "/api/hub") {
        return method == "GET";
    }
    if let Some(rest) = path.strip_prefix("/api/projects/") {
        let mut segs = rest.split('/');
        if segs.nth(1) == Some("secrets") {
            return false;
        }
    }
    if let Some(rest) = path.strip_prefix("/api/terminal-cards/") {
        if rest.ends_with("/handover-env") {
            return false;
        }
    }
    !matches!(
        path,
        "/api/integrations/test" | "/api/integrations/browser/install"
    )
}
