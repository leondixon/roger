use crate::events::ServerEvent;
use axum::{
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use ring::rand::{SecureRandom, SystemRandom};
use crate::models::AppSettings;
use roger_db::DeviceRecord;
use roger_phone::wire::VIEW_PATH;
use roger_protocol::{
    DEVICE_COOKIE_NAME, DEVICE_FORBIDDEN, DEVICE_TOKEN_PREFIX, PAIRING_CODE_MAX_ATTEMPTS, PAIRING_CODE_TTL_SECS,
};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 8;
const PAIR_FAILURE_LIMIT: usize = 10;
const PAIR_FAILURE_WINDOW: Duration = Duration::from_secs(60);
const LAST_SEEN_THROTTLE: Duration = Duration::from_secs(60);
pub(crate) const DEVICE_COOKIE_MAX_AGE_SECS: u64 = 31_536_000;
pub(crate) const DEVICE_ORIGINS_ENV: &str = "ROGER_DEVICE_ORIGINS";

struct PairingEntry {
    expires: Instant,
    attempts: u32,
}

struct Inner {
    codes: Mutex<HashMap<String, PairingEntry>>,
    failures: Mutex<VecDeque<Instant>>,
    last_seen: Mutex<HashMap<String, Instant>>,
    sockets: Mutex<HashMap<String, broadcast::Sender<()>>>,
    ttl: Duration,
    public_url: Mutex<Option<String>>,
    extra_origins: Vec<String>,
}

#[derive(Clone)]
pub struct DeviceService(Arc<Inner>);

#[derive(Debug, PartialEq, Eq)]
pub enum PairError {
    Invalid,
    RateLimited,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn normalize_origin(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn tidy_url(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/');
    (!url.is_empty()).then(|| url.to_string())
}

fn origin_of_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split('/').next()?;
    (!authority.is_empty()).then(|| normalize_origin(&format!("{scheme}://{authority}")))
}

fn env_origins() -> Vec<String> {
    std::env::var(DEVICE_ORIGINS_ENV)
        .unwrap_or_default()
        .split(',')
        .map(normalize_origin)
        .filter(|s| !s.is_empty())
        .collect()
}

fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub(crate) fn hash_token(token: &str) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes())
        .as_ref()
        .to_vec()
}

pub(crate) fn fill_random(buf: &mut [u8]) {
    SystemRandom::new()
        .fill(buf)
        .expect("system randomness unavailable");
}

pub(crate) fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

impl DeviceService {
    pub fn new(public_url: Option<String>) -> Self {
        Self::configured(
            public_url,
            env_origins(),
            Duration::from_secs(PAIRING_CODE_TTL_SECS),
        )
    }

    pub fn configured(
        public_url: Option<String>,
        extra_origins: Vec<String>,
        ttl: Duration,
    ) -> Self {
        Self(Arc::new(Inner {
            codes: Mutex::default(),
            failures: Mutex::default(),
            last_seen: Mutex::default(),
            sockets: Mutex::default(),
            ttl,
            public_url: Mutex::new(public_url.as_deref().and_then(tidy_url)),
            extra_origins: extra_origins.iter().map(|o| normalize_origin(o)).collect(),
        }))
    }

    pub fn install_url(&self) -> Option<String> {
        locked(&self.0.public_url).as_ref().map(|u| format!("{u}/m/"))
    }

    pub fn set_public_url(&self, url: &str) {
        *locked(&self.0.public_url) = tidy_url(url);
    }

    pub fn issue_code(&self) -> (String, i64) {
        let limit = 256 - 256 % CODE_ALPHABET.len();
        let mut raw = String::with_capacity(CODE_LEN);
        while raw.len() < CODE_LEN {
            let mut byte = [0u8; 1];
            fill_random(&mut byte);
            if (byte[0] as usize) < limit {
                raw.push(CODE_ALPHABET[byte[0] as usize % CODE_ALPHABET.len()] as char);
            }
        }
        let now = Instant::now();
        let mut codes = locked(&self.0.codes);
        codes.retain(|_, e| e.expires > now);
        codes.insert(
            raw.clone(),
            PairingEntry {
                expires: now + self.0.ttl,
                attempts: 0,
            },
        );
        let display = format!("{}-{}", &raw[..4], &raw[4..]);
        (display, now_unix() + self.0.ttl.as_secs() as i64)
    }

    pub fn redeem(&self, input: &str) -> Result<(), PairError> {
        let now = Instant::now();
        {
            let mut failures = locked(&self.0.failures);
            while failures
                .front()
                .is_some_and(|t| now.duration_since(*t) >= PAIR_FAILURE_WINDOW)
            {
                failures.pop_front();
            }
            if failures.len() >= PAIR_FAILURE_LIMIT {
                return Err(PairError::RateLimited);
            }
        }
        let code = normalize_code(input);
        let mut codes = locked(&self.0.codes);
        codes.retain(|_, e| e.expires > now);
        if codes.remove(&code).is_some() {
            return Ok(());
        }
        locked(&self.0.failures)
            .push_back(now);
        for entry in codes.values_mut() {
            entry.attempts += 1;
        }
        codes.retain(|_, e| e.attempts < PAIR_CODE_BURN);
        Err(PairError::Invalid)
    }

    pub fn should_touch(&self, device_id: &str) -> bool {
        let now = Instant::now();
        let mut seen = locked(&self.0.last_seen);
        match seen.get(device_id) {
            Some(t) if now.duration_since(*t) < LAST_SEEN_THROTTLE => false,
            _ => {
                seen.insert(device_id.to_string(), now);
                true
            }
        }
    }

    pub fn watch_revocation(&self, device_id: &str) -> broadcast::Receiver<()> {
        locked(&self.0.sockets)
            .entry(device_id.to_string())
            .or_insert_with(|| broadcast::channel(1).0)
            .subscribe()
    }

    pub fn close_sockets(&self, device_id: &str) {
        if let Some(tx) = locked(&self.0.sockets).remove(device_id) {
            let _ = tx.send(());
        }
    }

    pub fn origin_allowed(&self, origin: Option<&str>, headers: &HeaderMap) -> bool {
        let Some(origin) = origin.map(normalize_origin).filter(|o| !o.is_empty()) else {
            return false;
        };
        if self.0.extra_origins.contains(&origin) {
            return true;
        }
        if locked(&self.0.public_url)
            .as_deref()
            .and_then(origin_of_url)
            .is_some_and(|p| p == origin)
        {
            return true;
        }
        let Some((_, authority)) = origin.split_once("://") else {
            return false;
        };
        ["x-forwarded-host", "host"]
            .iter()
            .filter_map(|h| headers.get(*h).and_then(|v| v.to_str().ok()))
            .any(|h| h.trim().eq_ignore_ascii_case(authority))
    }
}

const PAIR_CODE_BURN: u32 = PAIRING_CODE_MAX_ATTEMPTS;

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(crate) fn device_route_allowed(method: &Method, path: &str) -> bool {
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
        return *method == Method::GET && path == "/api/devices/me";
    }
    if under(path, "/api/hub/devices") {
        return false;
    }
    if under(path, "/api/hub") {
        return *method == Method::GET;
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

pub(crate) fn member_route_denied(path: &str) -> bool {
    under(path, "/api/sync/hub") || under(path, "/api/hub/transfer")
}

pub(crate) fn device_needs_origin(method: &Method, path: &str) -> bool {
    !matches!(*method, Method::GET | Method::HEAD) || matches!(path, "/api/ws" | VIEW_PATH)
}

pub(crate) fn redact_settings(settings: &mut AppSettings) {
    settings.linear_api_key.clear();
    settings.slack_bot_token.clear();
    settings.slack_user_token.clear();
}

pub(crate) fn device_event_visible(event: &ServerEvent) -> bool {
    !matches!(
        event,
        ServerEvent::DevicesUpdated(_) | ServerEvent::WorkersUpdated(_)
    )
}

pub(crate) fn redact_event(event: ServerEvent) -> ServerEvent {
    match event {
        ServerEvent::SettingsUpdated(mut s) => {
            redact_settings(&mut s);
            ServerEvent::SettingsUpdated(s)
        }
        other => other,
    }
}


pub(crate) fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == DEVICE_COOKIE_NAME)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| v.starts_with(DEVICE_TOKEN_PREFIX))
}

pub(crate) fn authenticate_cookie(state_db: &crate::db::Database, token: &str) -> Option<DeviceRecord> {
    state_db
        .find_active_device_by_token_hash(&hash_token(token))
        .ok()
        .flatten()
}

pub(crate) fn forbidden(method: &Method, path: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": format!("{DEVICE_FORBIDDEN} {method} {path}") })),
    )
        .into_response()
}
