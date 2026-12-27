use roger_db::Database;
use roger_backend_models::models::AntigravityUsageResponse;
use crate::providers;
use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Mutex;

const SETTING_KEY: &str = "provider_limits";
const PLAN_WINDOWS: [&str; 3] = ["five_hour", "seven_day", "seven_day_overage_included"];
const CREDITS_WINDOW: &str = "credits";
const PLAN_WINDOW: &str = "plan";
const GEMINI_WINDOW: &str = "gemini";
const GEMINI_GROUP: &str = "Gemini Models";
const ANTIGRAVITY_CLEAR_ABOVE: f64 = 0.01;
pub const ANTIGRAVITY_QUOTA_ERROR_THRESHOLD: f64 = 0.01;
const UNDATED_WINDOW_HOURS: i64 = 5;
const HELD_CLI_OBSERVATIONS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LimitProvider {
    Claude,
    Antigravity,
}

impl LimitProvider {
    pub const ALL: [LimitProvider; 2] = [LimitProvider::Claude, LimitProvider::Antigravity];

    pub fn from_agent(agent_id: &str) -> Option<Self> {
        match agent_id.trim() {
            "claude" | "claude-cli" => Some(Self::Claude),
            "agy" => Some(Self::Antigravity),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitWindow {
    pub id: String,
    pub resets_at: Option<String>,
    pub in_credit_usage: bool,
    pub detected_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceededWindow {
    pub id: String,
    pub resets_at: Option<String>,
    pub in_credit_usage: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LimitObservation {
    pub exceeded: Vec<ExceededWindow>,
    pub cleared: Vec<String>,
    pub credits_clear: bool,
}

impl LimitObservation {
    pub fn is_empty(&self) -> bool {
        self.exceeded.is_empty() && self.cleared.is_empty() && !self.credits_clear
    }

    fn exceed(&mut self, id: &str, resets_at: Option<String>, in_credit_usage: bool) {
        if !self.exceeded.iter().any(|w| w.id == id) {
            self.exceeded.push(ExceededWindow {
                id: id.to_string(),
                resets_at,
                in_credit_usage,
            });
        }
    }

    fn drop_contradicted_clears(mut self) -> Self {
        let exceeded = &self.exceeded;
        self.cleared
            .retain(|id| !exceeded.iter().any(|w| &w.id == id));
        self
    }
}

pub use roger_backend_models::models::ProviderLimitState;

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredWindows {
    #[serde(default)]
    windows: Vec<LimitWindow>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredLimits {
    #[serde(default)]
    claude: StoredWindows,
    #[serde(default)]
    antigravity: StoredWindows,
}

impl StoredLimits {
    fn windows_mut(&mut self, provider: LimitProvider) -> &mut Vec<LimitWindow> {
        match provider {
            LimitProvider::Claude => &mut self.claude.windows,
            LimitProvider::Antigravity => &mut self.antigravity.windows,
        }
    }
}

fn load(conn: &Connection) -> Result<StoredLimits, String> {
    match Database::setting_value(conn, SETTING_KEY)? {
        Some(raw) => {
            serde_json::from_str(&raw).map_err(|e| format!("corrupt {SETTING_KEY} setting: {e}"))
        }
        None => Ok(StoredLimits::default()),
    }
}

fn update_windows(
    db: &Database,
    provider: LimitProvider,
    change: impl FnOnce(&mut Vec<LimitWindow>),
) -> Result<bool, String> {
    db.with_conn(|conn| {
        let mut stored = load(conn)?;
        let windows = stored.windows_mut(provider);
        let previous = windows.clone();
        change(windows);
        if *windows == previous {
            return Ok(false);
        }
        let changed = public_view(provider, &previous).differs(&public_view(provider, windows));
        let json = serde_json::to_string(&stored).map_err(|e| e.to_string())?;
        Database::save_setting_value(conn, SETTING_KEY, &json)?;
        Ok(changed)
    })
}

pub fn windows(db: &Database, provider: LimitProvider) -> Vec<LimitWindow> {
    match db.with_conn(load) {
        Ok(mut stored) => std::mem::take(stored.windows_mut(provider)),
        Err(e) => {
            eprintln!("[provider-limits] cannot read limit state: {e}");
            Vec::new()
        }
    }
}

pub fn limit_state(db: &Database, provider: LimitProvider) -> ProviderLimitState {
    public_view(provider, &windows(db, provider))
}

pub fn is_exhausted(db: &Database, provider: LimitProvider) -> bool {
    !windows(db, provider).is_empty()
}

pub fn apply(
    db: &Database,
    provider: LimitProvider,
    obs: &LimitObservation,
) -> Result<bool, String> {
    if obs.is_empty() {
        return Ok(false);
    }
    let now = Utc::now();
    update_windows(db, provider, |windows| {
        windows.retain(|w| !obs.cleared.contains(&w.id));
        if obs.credits_clear {
            windows.retain(|w| w.id != CREDITS_WINDOW && w.id != PLAN_WINDOW);
            windows.iter_mut().for_each(|w| w.in_credit_usage = false);
        }
        for seen in &obs.exceeded {
            if has_passed(seen.resets_at.as_deref(), now) {
                continue;
            }
            match windows.iter_mut().find(|w| w.id == seen.id) {
                Some(held) => {
                    held.resets_at = seen.resets_at.clone().or_else(|| {
                        held.resets_at
                            .take()
                            .filter(|at| !has_passed(Some(at), now))
                    });
                    held.in_credit_usage |= seen.in_credit_usage;
                    held.detected_at = now.to_rfc3339();
                }
                None => windows.push(LimitWindow {
                    id: seen.id.clone(),
                    resets_at: seen.resets_at.clone(),
                    in_credit_usage: seen.in_credit_usage,
                    detected_at: now.to_rfc3339(),
                }),
            }
        }
    })
}

pub fn drop_expired(db: &Database, provider: LimitProvider) -> Result<bool, String> {
    let now = Utc::now();
    update_windows(db, provider, |windows| {
        windows.retain(|w| match w.resets_at.as_deref() {
            Some(at) => !has_passed(Some(at), now),
            None => parse_time(&w.detected_at)
                .is_some_and(|seen| now - seen < Duration::hours(UNDATED_WINDOW_HOURS)),
        });
    })
}

fn public_view(provider: LimitProvider, windows: &[LimitWindow]) -> ProviderLimitState {
    if windows.is_empty() {
        return ProviderLimitState::default();
    }
    let in_credit_usage = windows.iter().any(|w| w.in_credit_usage);
    let reason = match provider {
        LimitProvider::Claude if in_credit_usage => "Claude is on credits",
        LimitProvider::Claude => "Claude hit its plan limit",
        LimitProvider::Antigravity => "Antigravity is out of Gemini quota",
    };
    let resets: Option<Vec<(DateTime<Utc>, &String)>> = windows
        .iter()
        .map(|w| {
            w.resets_at
                .as_ref()
                .and_then(|at| parse_time(at).map(|time| (time, at)))
        })
        .collect();
    ProviderLimitState {
        exhausted: true,
        in_credit_usage,
        reason: Some(reason.to_string()),
        resets_at: resets.and_then(|all| {
            all.into_iter()
                .max_by_key(|(time, _)| *time)
                .map(|(_, at)| at.clone())
        }),
        detected_at: windows
            .iter()
            .filter_map(|w| parse_time(&w.detected_at).map(|time| (time, &w.detected_at)))
            .min_by_key(|(time, _)| *time)
            .map(|(_, at)| at.clone()),
    }
}

pub fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn has_passed(at: Option<&str>, now: DateTime<Utc>) -> bool {
    at.and_then(parse_time).is_some_and(|t| t <= now)
}

fn unix_time(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_i64)
        .filter(|secs| *secs > 0)
        .and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0))
        .map(|t| t.to_rfc3339())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn observe_claude_pools(value: &Value) -> LimitObservation {
    let mut obs = LimitObservation::default();
    let Some(pools) = value
        .get("pools")
        .or_else(|| value.pointer("/result/pools"))
        .or_else(|| value.pointer("/params/pools"))
        .and_then(Value::as_array)
    else {
        return obs;
    };
    let now = Utc::now();
    for pool in pools {
        let pool_id = text(pool, "poolId").unwrap_or_default();
        let meters: Vec<&Value> = pool
            .get("meters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|m| !has_passed(text(m, "resetsAt"), now))
            .collect();
        let exceeded = |meter: &Value| {
            text(meter, "status") == Some("exceeded")
                || meter
                    .get("usedPercent")
                    .and_then(Value::as_f64)
                    .is_some_and(|used| used >= 100.0)
        };
        let below = |meter: &Value| {
            !exceeded(meter)
                && meter
                    .get("usedPercent")
                    .and_then(Value::as_f64)
                    .is_some_and(|used| used < 99.0)
        };
        if pool_id == PLAN_WINDOW {
            let mut any_exceeded = false;
            for meter in &meters {
                let Some(id) = text(meter, "meterId") else {
                    continue;
                };
                if exceeded(meter) {
                    any_exceeded = true;
                    obs.exceed(id, text(meter, "resetsAt").map(str::to_string), false);
                } else if below(meter) {
                    obs.cleared.push(id.to_string());
                }
            }
            if !any_exceeded && text(pool, "state") == Some("exhausted") {
                obs.exceed(PLAN_WINDOW, None, false);
            } else if !any_exceeded && !meters.is_empty() {
                obs.credits_clear = true;
            }
        } else if pool_id.starts_with("seven_day_")
            && !meters.is_empty()
            && meters.iter().all(|m| below(m))
        {
            obs.cleared.push(pool_id.to_string());
        }
    }
    obs.drop_contradicted_clears()
}

fn on_credits(info: &Value) -> bool {
    let flag = |key: &str| info.get(key).and_then(Value::as_bool);
    let denied = flag("isUsingOverage") == Some(false) && text(info, "status") != Some("rejected");
    flag("isUsingOverage") == Some(true)
        || flag("overageInUse") == Some(true)
        || (text(info, "rateLimitType") == Some("overage") && !denied)
}

pub fn observe_claude_rate_limit(info: &Value) -> LimitObservation {
    let mut obs = LimitObservation::default();
    let status = text(info, "status");
    let allowed = |status: Option<&str>| matches!(status, Some("allowed" | "allowed_warning"));
    let plan_kind = text(info, "rateLimitType").filter(|kind| PLAN_WINDOWS.contains(kind));
    let utilization = |entry: &Value| entry.get("utilization").and_then(Value::as_f64);
    let unified: Vec<(&str, &Value)> = PLAN_WINDOWS
        .iter()
        .filter_map(|id| {
            info.get("unifiedWindows")
                .and_then(|windows| windows.get(id))
                .map(|entry| (*id, entry))
        })
        .collect();

    if on_credits(info) {
        if let Some(kind) = plan_kind {
            obs.exceed(kind, unix_time(info.get("resetsAt")), true);
        } else {
            for (id, entry) in &unified {
                if text(entry, "status") == Some("rejected")
                    || utilization(entry).is_some_and(|u| u >= 1.0)
                {
                    obs.exceed(id, unix_time(entry.get("resetsAt")), true);
                }
            }
            if obs.exceeded.is_empty() {
                obs.exceed(CREDITS_WINDOW, None, true);
            }
        }
    } else {
        let refused = status == Some("rejected")
            || text(info, "errorCode") == Some("credits_required");
        if let Some(kind) = plan_kind.filter(|_| refused) {
            obs.exceed(kind, unix_time(info.get("resetsAt")), false);
        }
        for (id, entry) in &unified {
            if text(entry, "status") == Some("rejected") {
                obs.exceed(id, unix_time(entry.get("resetsAt")), false);
            } else if allowed(text(entry, "status"))
                && utilization(entry).is_some_and(|u| u < 0.99)
            {
                obs.cleared.push(id.to_string());
            }
        }
    }

    if info.get("isUsingOverage").and_then(Value::as_bool) == Some(false) && allowed(status) {
        obs.credits_clear = true;
        if let Some(kind) = plan_kind {
            if status == Some("allowed") && utilization(info).is_none_or(|u| u < 0.99) {
                obs.cleared.push(kind.to_string());
            }
        }
    }
    obs.drop_contradicted_clears()
}

pub fn observe_claude_prompt_error(error: &Value) -> LimitObservation {
    let Some(info) = error.pointer("/data/rateLimit").filter(|v| v.is_object()) else {
        let mut obs = LimitObservation::default();
        obs.exceed(PLAN_WINDOW, None, false);
        return obs;
    };
    let mut obs = observe_claude_rate_limit(info);
    let kind = text(info, "rateLimitType");
    if kind != Some("overage") {
        let id = kind.unwrap_or(PLAN_WINDOW);
        obs.exceed(id, unix_time(info.get("resetsAt")), on_credits(info));
        if let Some(later) = error.pointer("/data/resetsAt").and_then(Value::as_str) {
            if let Some(window) = obs.exceeded.iter_mut().find(|w| w.id == id) {
                window.resets_at = Some(later.to_string());
            }
        }
    }
    obs.drop_contradicted_clears()
}

pub fn observe_antigravity(usage: &AntigravityUsageResponse, exceeded_at: f64) -> LimitObservation {
    let mut obs = LimitObservation::default();
    if !usage.available {
        return obs;
    }
    let Some(group) = usage.groups.iter().find(|g| g.name == GEMINI_GROUP) else {
        return obs;
    };
    let now = Utc::now();
    let mut seen = false;
    let mut all_clear = true;
    for bucket in &group.buckets {
        if has_passed(bucket.reset_time.as_deref(), now) {
            continue;
        }
        seen = true;
        if bucket.remaining_fraction <= exceeded_at {
            obs.exceed(&bucket.id, bucket.reset_time.clone(), false);
        } else if bucket.remaining_fraction > ANTIGRAVITY_CLEAR_ABOVE {
            obs.cleared.push(bucket.id.clone());
        }
        all_clear &= bucket.remaining_fraction > ANTIGRAVITY_CLEAR_ABOVE;
    }
    if seen && all_clear {
        obs.cleared.push(GEMINI_WINDOW.to_string());
    }
    obs
}

pub fn is_antigravity_quota_error(error: &Value) -> bool {
    let lower = error.to_string().to_ascii_lowercase();
    error.get("code").and_then(Value::as_i64) == Some(-32003)
        || [
            "resource_exhausted",
            "quota exceeded",
            "exceeded your quota",
            "rate limit",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
}

pub fn observe_unverified_antigravity_error(error: &Value) -> LimitObservation {
    let lower = error.to_string().to_ascii_lowercase();
    let mut obs = LimitObservation::default();
    if error.get("code").and_then(Value::as_i64) == Some(-32003)
        || lower.contains("resource_exhausted")
        || lower.contains("quota")
    {
        obs.exceed(GEMINI_WINDOW, None, false);
    }
    obs
}

#[derive(Debug, Clone)]
pub struct ClaudeUsageUpdate {
    pub usage: Option<AntigravityUsageResponse>,
    pub limits: LimitObservation,
    pub partial: bool,
}

impl ClaudeUsageUpdate {
    pub fn from_pools(value: &Value) -> Self {
        Self {
            usage: providers::parse_claude_acp_quota_pools(value),
            limits: observe_claude_pools(value),
            partial: false,
        }
    }

    pub fn from_rate_limit(info: &Value) -> Self {
        Self {
            usage: providers::parse_claude_rate_limit_info(info),
            limits: observe_claude_rate_limit(info),
            partial: true,
        }
    }

    pub fn from_usage_update(update: &Value) -> Option<Self> {
        update
            .pointer("/_meta/_claude~1rateLimit")
            .or_else(|| update.pointer("/_meta/_claude/rateLimit"))
            .map(Self::from_rate_limit)
    }
}

// why: headless `claude -p` runs have no database handle, so the next CLI turn applies these.
static CLI_OBSERVATIONS: Mutex<Vec<LimitObservation>> = Mutex::new(Vec::new());

pub fn hold_cli_observation(obs: LimitObservation) {
    if obs.is_empty() {
        return;
    }
    if let Ok(mut held) = CLI_OBSERVATIONS.lock() {
        if held.len() >= HELD_CLI_OBSERVATIONS {
            held.remove(0);
        }
        held.push(obs);
    }
}

pub fn take_cli_observations() -> Vec<LimitObservation> {
    CLI_OBSERVATIONS
        .lock()
        .map(|mut held| std::mem::take(&mut *held))
        .unwrap_or_default()
}
