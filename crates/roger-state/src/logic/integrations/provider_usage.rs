use super::dates::{parse_iso_ms, DAY_MS, MINUTE_MS};
use super::models::ModelBrand;
use super::text::{contains_ignore_case, non_empty, trimmed};
use roger_protocol::{
    AntigravityQuotaBucket, AntigravityUsageResponse, IntegrationCheck, IntegrationsStatusResponse,
};

pub const USAGE_WARNING_PCT: f64 = 25.0;
pub const USAGE_DANGER_PCT: f64 = 10.0;
pub const USAGE_FOCUS_THROTTLE_MS: i64 = 2 * MINUTE_MS;
pub const FIVE_HOUR_WINDOW_MS: i64 = 5 * 60 * MINUTE_MS;
pub const WEEKLY_WINDOW_MS: i64 = 7 * DAY_MS;

const PACING_SKEW_TOLERANCE_MS: i64 = 5 * MINUTE_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsageProvider {
    Claude,
    Antigravity,
}

impl UsageProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
        }
    }

    pub fn brand(self) -> ModelBrand {
        match self {
            Self::Claude => ModelBrand::Claude,
            Self::Antigravity => ModelBrand::Gemini,
        }
    }

    fn unsynced_message(self) -> &'static str {
        match self {
            Self::Claude => "Send a message with Claude to sync live usage.",
            Self::Antigravity => "Usage data not available yet.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageTone {
    Ok,
    Warning,
    Danger,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageWindowKey {
    FiveHour,
    Weekly,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacingStatus {
    Under,
    OnPace,
    Over,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsagePacing {
    pub expected_remaining_pct: f64,
    pub expected_used_pct: f64,
    pub actual_remaining_pct: f64,
    pub actual_used_pct: f64,
    pub delta_pct: i64,
    pub status: PacingStatus,
    pub summary: String,
    pub short_label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindowSplit {
    pub key: UsageWindowKey,
    pub label: String,
    pub pct: i64,
    pub remaining_pct: f64,
    pub tone: UsageTone,
    pub reset_label: Option<String>,
    pub group_name: Option<String>,
    pub pacing: Option<UsagePacing>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageBucketView {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_pct: f64,
    pub used_pct: f64,
    pub tone: UsageTone,
    pub reset_label: Option<String>,
    pub pacing: Option<UsagePacing>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageGroupView {
    pub name: String,
    pub buckets: Vec<UsageBucketView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageState {
    Ready,
    Loading,
    Unsynced,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderUsageSummary {
    pub provider: UsageProvider,
    pub visible: bool,
    pub state: UsageState,
    pub headline_pct: Option<i64>,
    pub headline_window_label: Option<String>,
    pub tone: UsageTone,
    pub windows: Vec<UsageWindowSplit>,
    pub groups: Vec<UsageGroupView>,
    pub message: Option<String>,
    pub fetched_at_label: Option<String>,
    pub needs_settings: bool,
}

pub fn classify_usage_tone(remaining_pct: Option<f64>) -> UsageTone {
    match remaining_pct.filter(|pct| pct.is_finite()) {
        None => UsageTone::Muted,
        Some(pct) if pct <= USAGE_DANGER_PCT => UsageTone::Danger,
        Some(pct) if pct <= USAGE_WARNING_PCT => UsageTone::Warning,
        Some(_) => UsageTone::Ok,
    }
}

pub fn is_reset_expired(reset_time: Option<&str>, now_ms: i64) -> bool {
    reset_time
        .and_then(parse_iso_ms)
        .is_some_and(|reset| reset <= now_ms)
}

pub fn format_reset_countdown(reset_time: Option<&str>, now_ms: i64) -> Option<String> {
    let left = reset_time.and_then(parse_iso_ms)? - now_ms;
    if left <= 0 {
        return None;
    }
    let minutes = (left + MINUTE_MS - 1) / MINUTE_MS;
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    Some(match (days, hours) {
        (0, 0) => format!("Resets in {mins}m"),
        (0, _) if mins == 0 => format!("Resets in {hours}h"),
        (0, _) => format!("Resets in {hours}h {mins}m"),
        (_, 0) => format!("Resets in {days}d"),
        _ => format!("Resets in {days}d {hours}h"),
    })
}

pub fn format_fetched_age(fetched_at: Option<&str>, now_ms: i64) -> Option<String> {
    let seconds = (now_ms - fetched_at.and_then(parse_iso_ms)?)
        .div_euclid(1000)
        .max(0);
    let minutes = seconds / 60;
    Some(match seconds {
        0..45 => "Updated just now".to_string(),
        _ if minutes < 60 => format!("Updated {minutes}m ago"),
        _ if minutes < 1440 => format!("Updated {}h ago", minutes / 60),
        _ => format!("Updated {}d ago", minutes / 1440),
    })
}

fn clamp_pct(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowKind {
    FiveHour,
    Weekly,
    ModelWeekly,
    Other,
}

fn window_kind(window: &str) -> WindowKind {
    match window.trim().to_lowercase().as_str() {
        "5h" | "pt5h" | "five_hour" | "5-hour" => WindowKind::FiveHour,
        "weekly" | "p7d" | "seven_day" | "7d" => WindowKind::Weekly,
        "model_weekly" => WindowKind::ModelWeekly,
        _ => WindowKind::Other,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PacingInput<'a> {
    pub window: &'a str,
    pub reset_time: Option<&'a str>,
    pub remaining_pct: f64,
    pub used_pct: Option<f64>,
    pub now_ms: i64,
}

pub fn compute_usage_pacing(input: &PacingInput) -> Option<UsagePacing> {
    let kind = window_kind(input.window);
    let duration_ms = match kind {
        WindowKind::FiveHour => FIVE_HOUR_WINDOW_MS,
        WindowKind::Weekly | WindowKind::ModelWeekly => WEEKLY_WINDOW_MS,
        WindowKind::Other => return None,
    };
    let remaining_ms = input.reset_time.and_then(parse_iso_ms)? - input.now_ms;
    if remaining_ms <= 0 || remaining_ms > duration_ms + PACING_SKEW_TOLERANCE_MS {
        return None;
    }

    let actual_remaining_pct = clamp_pct(input.remaining_pct);
    let actual_used_pct = clamp_pct(
        input
            .used_pct
            .filter(|pct| pct.is_finite())
            .unwrap_or(100.0 - actual_remaining_pct),
    );
    if kind == WindowKind::FiveHour && (actual_used_pct <= 0.0 || actual_remaining_pct >= 100.0) {
        return None;
    }

    let expected_remaining_pct = clamp_pct(remaining_ms as f64 / duration_ms as f64 * 100.0);
    let expected_used_pct = clamp_pct(100.0 - expected_remaining_pct);
    let delta_pct = round(actual_used_pct - expected_used_pct);
    let (status, pace) = match delta_pct {
        -1..=1 => (PacingStatus::OnPace, "on pace".to_string()),
        2.. => (PacingStatus::Over, format!("{delta_pct}% over pace")),
        _ => (PacingStatus::Under, format!("{}% under pace", -delta_pct)),
    };
    let expected = round(expected_remaining_pct);
    Some(UsagePacing {
        expected_remaining_pct,
        expected_used_pct,
        actual_remaining_pct,
        actual_used_pct,
        delta_pct,
        status,
        summary: format!(
            "{}% left vs {expected}% expected ({pace})",
            round(actual_remaining_pct)
        ),
        short_label: format!("Expected {expected}% left"),
    })
}

fn fallback_split_label(bucket: &UsageBucketView) -> String {
    non_empty(&bucket.window.trim().to_lowercase())
        .or_else(|| non_empty(bucket.name.trim()))
        .or_else(|| non_empty(bucket.id.trim()))
        .unwrap_or("limit")
        .to_string()
}

fn bucket_window_label(bucket: &UsageBucketView) -> &str {
    let window = bucket.window.trim();
    if window.eq_ignore_ascii_case("5h") {
        "5h limit"
    } else if window.eq_ignore_ascii_case("weekly") {
        "Weekly limit"
    } else {
        non_empty(bucket.name.trim())
            .or_else(|| non_empty(window))
            .unwrap_or(bucket.id.trim())
    }
}

fn message_needs_settings(message: &str) -> bool {
    [
        "not found",
        "not signed in",
        "sign in",
        "signed in",
        "login",
        "log in",
        "authenticat",
    ]
    .iter()
    .any(|phrase| contains_ignore_case(message, phrase))
}

fn bucket_view(bucket: &AntigravityQuotaBucket, now_ms: i64) -> UsageBucketView {
    let remaining_pct = clamp_pct(bucket.remaining_pct);
    let used_pct = clamp_pct(bucket.used_pct);
    let reset_time = bucket.reset_time.as_deref();
    UsageBucketView {
        id: bucket.id.clone(),
        name: bucket.name.clone(),
        window: bucket.window.clone(),
        remaining_pct,
        used_pct,
        tone: classify_usage_tone(Some(remaining_pct)),
        reset_label: format_reset_countdown(reset_time, now_ms),
        pacing: compute_usage_pacing(&PacingInput {
            window: &bucket.window,
            reset_time,
            remaining_pct,
            used_pct: Some(used_pct),
            now_ms,
        }),
    }
}

fn active_groups(usage: &AntigravityUsageResponse, now_ms: i64) -> Vec<UsageGroupView> {
    usage
        .groups
        .iter()
        .map(|group| UsageGroupView {
            name: group.name.clone(),
            buckets: group
                .buckets
                .iter()
                .filter(|b| !is_reset_expired(b.reset_time.as_deref(), now_ms))
                .map(|b| bucket_view(b, now_ms))
                .collect(),
        })
        .filter(|group| !group.buckets.is_empty())
        .collect()
}

type GroupedBucket<'a> = (&'a UsageGroupView, &'a UsageBucketView);

fn lowest(groups: &[UsageGroupView], kind: Option<WindowKind>) -> Option<GroupedBucket<'_>> {
    groups
        .iter()
        .flat_map(|group| group.buckets.iter().map(move |bucket| (group, bucket)))
        .filter(|(_, bucket)| kind.is_none_or(|kind| window_kind(&bucket.window) == kind))
        .min_by(|(_, a), (_, b)| a.remaining_pct.total_cmp(&b.remaining_pct))
}

fn window_splits(
    provider: UsageProvider,
    groups: &[UsageGroupView],
    tightest: GroupedBucket,
) -> Vec<UsageWindowSplit> {
    let split = |key, label: String, (group, bucket): GroupedBucket| UsageWindowSplit {
        key,
        label,
        pct: round(bucket.remaining_pct),
        remaining_pct: bucket.remaining_pct,
        tone: bucket.tone,
        reset_label: bucket.reset_label.clone(),
        group_name: (groups.len() > 1).then(|| group.name.clone()),
        pacing: bucket.pacing.clone(),
    };
    let five_hour = lowest(groups, Some(WindowKind::FiveHour))
        .map(|found| split(UsageWindowKey::FiveHour, "5h".to_string(), found));
    let weekly = lowest(groups, Some(WindowKind::Weekly))
        .or_else(|| lowest(groups, Some(WindowKind::ModelWeekly)))
        .map(|found| split(UsageWindowKey::Weekly, "weekly".to_string(), found));
    let untouched_five_hour = || UsageWindowSplit {
        key: UsageWindowKey::FiveHour,
        label: "5h".to_string(),
        pct: 100,
        remaining_pct: 100.0,
        tone: UsageTone::Ok,
        reset_label: None,
        group_name: None,
        pacing: None,
    };
    match (five_hour, weekly) {
        (None, None) => {
            let other = split(
                UsageWindowKey::Other,
                fallback_split_label(tightest.1),
                tightest,
            );
            if provider == UsageProvider::Claude {
                vec![untouched_five_hour(), other]
            } else {
                vec![other]
            }
        }
        (Some(five_hour), None) => vec![five_hour],
        (five_hour, Some(weekly)) => {
            vec![five_hour.unwrap_or_else(untouched_five_hour), weekly]
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UsageSource<'a> {
    pub usage: Option<&'a AntigravityUsageResponse>,
    pub loading: bool,
    pub error: Option<&'a str>,
}

pub fn summarize_provider_usage(
    provider: UsageProvider,
    integration: Option<&IntegrationCheck>,
    source: UsageSource,
    now_ms: i64,
) -> ProviderUsageSummary {
    let UsageSource {
        usage,
        loading,
        error,
    } = source;
    let groups = usage
        .filter(|usage| usage.available)
        .map(|usage| active_groups(usage, now_ms))
        .unwrap_or_default();
    let connected = integration.is_some_and(|check| check.available);
    let summary = |state, message: Option<String>, needs_settings| ProviderUsageSummary {
        provider,
        visible: connected,
        state,
        headline_pct: None,
        headline_window_label: None,
        tone: UsageTone::Muted,
        windows: Vec::new(),
        groups: Vec::new(),
        message,
        fetched_at_label: format_fetched_age(usage.map(|u| u.fetched_at.as_str()), now_ms),
        needs_settings,
    };

    if let Some(tightest) = lowest(&groups, None) {
        let (group, bucket) = tightest;
        let window = bucket_window_label(bucket);
        let headline = if groups.len() > 1 && !group.name.is_empty() {
            format!("{} · {window}", group.name)
        } else {
            window.to_string()
        };
        return ProviderUsageSummary {
            visible: true,
            headline_pct: Some(round(bucket.remaining_pct)),
            headline_window_label: Some(headline).filter(|label| !label.is_empty()),
            tone: bucket.tone,
            windows: window_splits(provider, &groups, tightest),
            groups,
            ..summary(UsageState::Ready, None, false)
        };
    }
    if loading && usage.is_none() {
        let message = Some("Checking usage…".to_string());
        return summary(UsageState::Loading, message, !connected);
    }
    if let Some(message) =
        trimmed(error).or_else(|| trimmed(usage.and_then(|u| u.error.as_deref())))
    {
        return summary(
            UsageState::Error,
            Some(message.to_string()),
            !connected || message_needs_settings(message),
        );
    }
    let message = trimmed(usage.and_then(|u| u.description.as_deref()))
        .unwrap_or(provider.unsynced_message());
    summary(UsageState::Unsynced, Some(message.to_string()), !connected)
}

pub fn build_visible_provider_usage(
    integrations: Option<&IntegrationsStatusResponse>,
    claude: UsageSource,
    antigravity: UsageSource,
    now_ms: i64,
) -> Vec<ProviderUsageSummary> {
    [
        summarize_provider_usage(
            UsageProvider::Claude,
            integrations.map(|i| &i.claude_code),
            claude,
            now_ms,
        ),
        summarize_provider_usage(
            UsageProvider::Antigravity,
            integrations.map(|i| &i.antigravity),
            antigravity,
            now_ms,
        ),
    ]
    .into_iter()
    .filter(|summary| summary.visible)
    .collect()
}

pub fn should_refresh_usage_on_focus(last_attempt_ms: i64, now_ms: i64) -> bool {
    now_ms - last_attempt_ms >= USAGE_FOCUS_THROTTLE_MS
}

pub fn providers_from_agent_id(agent_id: &str) -> &'static [UsageProvider] {
    match agent_id.trim().to_lowercase().as_str() {
        "orchestration" => &[UsageProvider::Claude, UsageProvider::Antigravity],
        "agy" | "antigravity" => &[UsageProvider::Antigravity],
        "claude" | "claude-cli" | "claude_code" => &[UsageProvider::Claude],
        _ => &[],
    }
}
