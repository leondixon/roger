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
