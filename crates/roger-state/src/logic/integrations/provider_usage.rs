use super::dates::{parse_iso_ms, DAY_MS, MINUTE_MS};
use super::models::ModelBrand;
use super::text::{contains_ignore_case, non_empty, trimmed};
use roger_protocol::{
    AntigravityQuotaBucket, AntigravityUsageResponse, IntegrationCheck, IntegrationsStatusResponse,
};

pub const USAGE_WARNING_PCT: f64 = 25.0;
pub const USAGE_DANGER_PCT: f64 = 10.0;
pub const USAGE_FOCUS_THROTTLE_MS: i64 = 2 * MINUTE_MS;
pub const USAGE_POLL_INTERVAL_MS: i64 = 5 * MINUTE_MS;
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

fn window_splits(groups: &[UsageGroupView], tightest: GroupedBucket) -> Vec<UsageWindowSplit> {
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
            let label = fallback_split_label(tightest.1);
            vec![split(UsageWindowKey::Other, label, tightest)]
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
            windows: window_splits(&groups, tightest),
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

/// The providers whose usage an agent draws on; empty when it draws on neither.
pub fn providers_from_agent_id(agent_id: &str) -> &'static [UsageProvider] {
    match agent_id.trim().to_lowercase().as_str() {
        "orchestration" => &[UsageProvider::Claude, UsageProvider::Antigravity],
        "agy" | "antigravity" => &[UsageProvider::Antigravity],
        "claude" | "claude-cli" | "claude_code" => &[UsageProvider::Claude],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::super::dates::iso_from_ms;
    use super::*;
    use roger_protocol::AntigravityQuotaGroup;

    const HOUR_MS: i64 = 60 * MINUTE_MS;
    const NOW: i64 = 1_798_054_800_000;

    fn iso(offset_ms: i64) -> String {
        iso_from_ms(NOW + offset_ms)
    }

    fn check(available: bool) -> IntegrationCheck {
        IntegrationCheck {
            available,
            ..IntegrationCheck::default()
        }
    }

    fn bucket(
        id: &str,
        name: &str,
        window: &str,
        pct: f64,
        reset_in: i64,
    ) -> AntigravityQuotaBucket {
        AntigravityQuotaBucket {
            id: id.to_string(),
            name: name.to_string(),
            window: window.to_string(),
            remaining_fraction: pct / 100.0,
            remaining_pct: pct,
            used_pct: 100.0 - pct,
            reset_time: Some(iso(reset_in)),
            description: None,
        }
    }

    fn group(name: &str, buckets: Vec<AntigravityQuotaBucket>) -> AntigravityQuotaGroup {
        AntigravityQuotaGroup {
            name: name.to_string(),
            description: None,
            buckets,
        }
    }

    fn usage(groups: Vec<AntigravityQuotaGroup>) -> AntigravityUsageResponse {
        AntigravityUsageResponse {
            available: true,
            groups,
            fetched_at: iso(-30_000),
            ..AntigravityUsageResponse::default()
        }
    }

    fn summarize(
        provider: UsageProvider,
        groups: Vec<AntigravityQuotaGroup>,
    ) -> ProviderUsageSummary {
        let usage = usage(groups);
        summarize_provider_usage(
            provider,
            Some(&check(true)),
            UsageSource {
                usage: Some(&usage),
                ..UsageSource::default()
            },
            NOW,
        )
    }

    fn claude_summary(buckets: Vec<AntigravityQuotaBucket>) -> ProviderUsageSummary {
        summarize(UsageProvider::Claude, vec![group("Claude", buckets)])
    }

    fn splits(summary: &ProviderUsageSummary) -> Vec<(UsageWindowKey, &str, i64, UsageTone)> {
        summary
            .windows
            .iter()
            .map(|w| (w.key, w.label.as_str(), w.pct, w.tone))
            .collect()
    }

    fn pacing(window: &str, reset_in: i64, remaining: f64) -> Option<UsagePacing> {
        compute_usage_pacing(&PacingInput {
            window,
            reset_time: Some(&iso(reset_in)),
            remaining_pct: remaining,
            used_pct: Some(100.0 - remaining),
            now_ms: NOW,
        })
    }

    #[test]
    fn tones_follow_the_thresholds() {
        for (pct, tone) in [
            (None, UsageTone::Muted),
            (Some(f64::NAN), UsageTone::Muted),
            (Some(0.0), UsageTone::Danger),
            (Some(10.0), UsageTone::Danger),
            (Some(10.1), UsageTone::Warning),
            (Some(25.0), UsageTone::Warning),
            (Some(25.1), UsageTone::Ok),
            (Some(100.0), UsageTone::Ok),
        ] {
            assert_eq!(classify_usage_tone(pct), tone, "{pct:?}");
        }
    }

    #[test]
    fn detects_expired_reset_times() {
        for raw in [None, Some(""), Some("not-a-date")] {
            assert!(!is_reset_expired(raw, NOW));
        }
        assert!(is_reset_expired(Some(&iso(-1)), NOW));
        assert!(is_reset_expired(Some(&iso(0)), NOW));
        assert!(!is_reset_expired(Some(&iso(60_000)), NOW));
    }

    #[test]
    fn formats_reset_countdowns() {
        assert_eq!(format_reset_countdown(None, NOW), None);
        assert_eq!(format_reset_countdown(Some(&iso(-5_000)), NOW), None);
        for (offset, label) in [
            (30_000, "Resets in 1m"),
            (42 * MINUTE_MS, "Resets in 42m"),
            (3 * HOUR_MS, "Resets in 3h"),
            (3 * HOUR_MS + 18 * MINUTE_MS, "Resets in 3h 18m"),
            (2 * DAY_MS, "Resets in 2d"),
            (4 * DAY_MS + 8 * HOUR_MS, "Resets in 4d 8h"),
        ] {
            assert_eq!(
                format_reset_countdown(Some(&iso(offset)), NOW).as_deref(),
                Some(label)
            );
        }
    }

    #[test]
    fn formats_fetched_age() {
        assert_eq!(format_fetched_age(None, NOW), None);
        assert_eq!(format_fetched_age(Some("bad"), NOW), None);
        for (offset, label) in [
            (-10_000, "Updated just now"),
            (-4 * MINUTE_MS, "Updated 4m ago"),
            (-2 * HOUR_MS, "Updated 2h ago"),
            (-3 * DAY_MS, "Updated 3d ago"),
        ] {
            assert_eq!(
                format_fetched_age(Some(&iso(offset)), NOW).as_deref(),
                Some(label)
            );
        }
    }

    #[test]
    fn the_headline_is_the_tightest_bucket_of_any_group() {
        let summary = summarize(
            UsageProvider::Antigravity,
            vec![
                group(
                    "Gemini Models",
                    vec![
                        bucket("gemini-5h", "5-hour limit", "5h", 94.0, 3 * HOUR_MS),
                        bucket("gemini-weekly", "Weekly limit", "weekly", 62.4, 4 * DAY_MS),
                    ],
                ),
                group(
                    "Claude and GPT models",
                    vec![bucket(
                        "3p-weekly",
                        "Weekly limit",
                        "weekly",
                        22.0,
                        2 * DAY_MS,
                    )],
                ),
            ],
        );
        assert!(summary.visible);
        assert_eq!(summary.state, UsageState::Ready);
        assert_eq!(summary.headline_pct, Some(22));
        assert_eq!(summary.tone, UsageTone::Warning);
        assert_eq!(
            summary.headline_window_label.as_deref(),
            Some("Claude and GPT models · Weekly limit")
        );
        assert_eq!(
            summary.windows,
            [
                UsageWindowSplit {
                    key: UsageWindowKey::FiveHour,
                    label: "5h".to_string(),
                    pct: 94,
                    remaining_pct: 94.0,
                    tone: UsageTone::Ok,
                    reset_label: Some("Resets in 3h".to_string()),
                    group_name: Some("Gemini Models".to_string()),
                    pacing: Some(UsagePacing {
                        expected_remaining_pct: 60.0,
                        expected_used_pct: 40.0,
                        actual_remaining_pct: 94.0,
                        actual_used_pct: 6.0,
                        delta_pct: -34,
                        status: PacingStatus::Under,
                        summary: "94% left vs 60% expected (34% under pace)".to_string(),
                        short_label: "Expected 60% left".to_string(),
                    }),
                },
                UsageWindowSplit {
                    key: UsageWindowKey::Weekly,
                    label: "weekly".to_string(),
                    pct: 22,
                    remaining_pct: 22.0,
                    tone: UsageTone::Warning,
                    reset_label: Some("Resets in 2d".to_string()),
                    group_name: Some("Claude and GPT models".to_string()),
                    pacing: Some(UsagePacing {
                        expected_remaining_pct: 2.0 / 7.0 * 100.0,
                        expected_used_pct: 100.0 - 2.0 / 7.0 * 100.0,
                        actual_remaining_pct: 22.0,
                        actual_used_pct: 78.0,
                        delta_pct: 7,
                        status: PacingStatus::Over,
                        summary: "22% left vs 29% expected (7% over pace)".to_string(),
                        short_label: "Expected 29% left".to_string(),
                    }),
                },
            ]
        );
        assert_eq!(summary.groups.len(), 2);
        assert_eq!(
            summary.fetched_at_label.as_deref(),
            Some("Updated just now")
        );
        assert!(!summary.needs_settings);
    }

    #[test]
    fn five_hours_comes_before_weekly_with_its_own_tone() {
        let summary = claude_summary(vec![
            bucket("claude-weekly", "Weekly limit", "P7D", 84.0, 5 * DAY_MS),
            bucket("claude-5h", "5-hour limit", "PT5H", 8.0, 45 * MINUTE_MS),
        ]);
        assert_eq!(
            splits(&summary),
            [
                (UsageWindowKey::FiveHour, "5h", 8, UsageTone::Danger),
                (UsageWindowKey::Weekly, "weekly", 84, UsageTone::Ok),
            ]
        );
        let labels: Vec<_> = summary
            .windows
            .iter()
            .map(|w| w.reset_label.as_deref().unwrap())
            .collect();
        assert_eq!(labels, ["Resets in 45m", "Resets in 5d"]);
        assert!(summary.windows.iter().all(|w| w.group_name.is_none()));
        let paces: Vec<_> = summary
            .windows
            .iter()
            .map(|w| w.pacing.as_ref().unwrap().summary.as_str())
            .collect();
        assert_eq!(
            paces,
            [
                "8% left vs 15% expected (7% over pace)",
                "84% left vs 71% expected (13% under pace)"
            ]
        );
    }

    #[test]
    fn missing_windows_are_filled_or_replaced() {
        let ok = UsageTone::Ok;
        let full = (UsageWindowKey::FiveHour, "5h", 100, ok);

        let only_5h = claude_summary(vec![bucket(
            "claude-5h",
            "5-hour limit",
            "5h",
            77.0,
            2 * HOUR_MS,
        )]);
        assert_eq!(splits(&only_5h), [(UsageWindowKey::FiveHour, "5h", 77, ok)]);

        let only_weekly = claude_summary(vec![bucket(
            "3p-weekly",
            "Weekly limit",
            "weekly",
            65.0,
            3 * DAY_MS,
        )]);
        assert_eq!(
            splits(&only_weekly),
            [full, (UsageWindowKey::Weekly, "weekly", 65, ok)]
        );
        assert_eq!(only_weekly.windows[0].pacing, None);
        assert_eq!(only_weekly.windows[0].reset_label, None);
        assert_eq!(
            only_weekly.windows[1].pacing.as_ref().unwrap().summary,
            "65% left vs 43% expected (22% under pace)"
        );

        let expired_5h = claude_summary(vec![
            bucket("claude-5h", "5-hour limit", "5h", 10.0, -1_000),
            bucket("claude-weekly", "Weekly limit", "weekly", 52.0, 4 * DAY_MS),
        ]);
        assert_eq!(
            splits(&expired_5h),
            [full, (UsageWindowKey::Weekly, "weekly", 52, ok)]
        );

        let opus = |pct| {
            bucket(
                "claude-model-seven_day_opus",
                "Opus weekly",
                "model_weekly",
                pct,
                4 * DAY_MS,
            )
        };
        let primary = claude_summary(vec![
            bucket("claude-weekly", "Weekly limit", "weekly", 72.0, 4 * DAY_MS),
            opus(15.0),
        ]);
        assert_eq!(
            splits(&primary),
            [full, (UsageWindowKey::Weekly, "weekly", 72, ok)]
        );

        assert_eq!(
            splits(&claude_summary(vec![opus(24.0)])),
            [
                full,
                (UsageWindowKey::Weekly, "weekly", 24, UsageTone::Warning)
            ]
        );

        let monthly = claude_summary(vec![bucket(
            "claude-extra-usage",
            "Extra usage",
            "monthly",
            40.0,
            12 * DAY_MS,
        )]);
        assert_eq!(
            splits(&monthly),
            [(UsageWindowKey::Other, "monthly", 40, ok)]
        );
    }

    #[test]
    fn unsynced_once_every_bucket_expires() {
        let summary = claude_summary(vec![bucket(
            "claude-5h",
            "5-hour limit",
            "5h",
            5.0,
            -60_000,
        )]);
        assert!(summary.visible);
        assert_eq!(summary.state, UsageState::Unsynced);
        assert_eq!(summary.headline_pct, None);
        assert_eq!(summary.tone, UsageTone::Muted);
        assert!(summary.windows.is_empty());
        assert_eq!(
            summary.message.as_deref(),
            Some("Send a message with Claude to sync live usage.")
        );
    }

    #[test]
    fn visibility_loading_and_errors() {
        let disconnected = summarize_provider_usage(
            UsageProvider::Claude,
            Some(&check(false)),
            UsageSource::default(),
            NOW,
        );
        assert!(!disconnected.visible);

        let loading = summarize_provider_usage(
            UsageProvider::Antigravity,
            Some(&check(true)),
            UsageSource {
                loading: true,
                ..UsageSource::default()
            },
            NOW,
        );
        assert!(loading.visible);
        assert_eq!(loading.state, UsageState::Loading);
        assert_eq!(loading.headline_pct, None);
        assert!(loading.windows.is_empty());

        let failed = AntigravityUsageResponse {
            available: false,
            error: Some("Timed out after 10s".to_string()),
            ..usage(Vec::new())
        };
        let errored = summarize_provider_usage(
            UsageProvider::Antigravity,
            Some(&check(true)),
            UsageSource {
                usage: Some(&failed),
                loading: false,
                error: Some("Timed out after 10s"),
            },
            NOW,
        );
        assert!(errored.visible);
        assert_eq!(errored.state, UsageState::Error);
        assert!(errored.windows.is_empty());
        assert_eq!(errored.message.as_deref(), Some("Timed out after 10s"));
        assert!(!errored.needs_settings);
        assert!(message_needs_settings("Please Log In first"));

        let unsynced = AntigravityUsageResponse {
            available: false,
            description: Some("Send a message with Claude to sync live usage.".to_string()),
            ..usage(Vec::new())
        };
        let visible = build_visible_provider_usage(
            Some(&IntegrationsStatusResponse {
                claude_code: check(true),
                antigravity: check(false),
            }),
            UsageSource {
                usage: Some(&unsynced),
                ..UsageSource::default()
            },
            UsageSource::default(),
            NOW,
        );
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].provider, UsageProvider::Claude);
        assert_eq!(visible[0].state, UsageState::Unsynced);
    }

    #[test]
    fn nothing_shows_when_neither_provider_is_connected() {
        let visible = build_visible_provider_usage(
            Some(&IntegrationsStatusResponse {
                claude_code: check(false),
                antigravity: check(false),
            }),
            UsageSource::default(),
            UsageSource::default(),
            NOW,
        );
        assert!(visible.is_empty());
    }

    #[test]
    fn pacing_compares_use_with_elapsed_time() {
        let under = pacing("5h", 3 * HOUR_MS, 84.0).unwrap();
        assert_eq!(
            (under.expected_remaining_pct, under.expected_used_pct),
            (60.0, 40.0)
        );
        assert_eq!((under.delta_pct, under.status), (-24, PacingStatus::Under));
        assert_eq!(under.summary, "84% left vs 60% expected (24% under pace)");
        assert_eq!(under.short_label, "Expected 60% left");

        let on_pace = pacing("PT5H", 5 * HOUR_MS / 2, 49.0).unwrap();
        assert_eq!(on_pace.status, PacingStatus::OnPace);
        assert_eq!(on_pace.summary, "49% left vs 50% expected (on pace)");

        let over = pacing("weekly", 7 * DAY_MS / 2, 20.0).unwrap();
        assert_eq!(over.delta_pct, 30);
        assert_eq!(over.status, PacingStatus::Over);
        assert_eq!(over.summary, "20% left vs 50% expected (30% over pace)");

        assert_eq!(
            pacing("model_weekly", 7 * DAY_MS / 2, 50.0).unwrap().status,
            PacingStatus::OnPace
        );
    }

    #[test]
    fn no_pacing_without_a_running_known_window() {
        assert_eq!(pacing("monthly", 10 * DAY_MS, 40.0), None);
        for reset_time in [None, Some("invalid")] {
            assert_eq!(
                compute_usage_pacing(&PacingInput {
                    window: "5h",
                    reset_time,
                    remaining_pct: 80.0,
                    used_pct: Some(20.0),
                    now_ms: NOW,
                }),
                None
            );
        }
        assert_eq!(pacing("5h", -1_000, 80.0), None);
        assert_eq!(pacing("5h", 6 * HOUR_MS, 80.0), None);
        assert_eq!(pacing("5h", 3 * HOUR_MS, 100.0), None);
    }

    #[test]
    fn an_unused_weekly_window_still_has_pacing() {
        let unused = pacing("weekly", 7 * DAY_MS / 2, 100.0).unwrap();
        assert_eq!(unused.expected_remaining_pct, 50.0);
        assert_eq!(unused.status, PacingStatus::Under);
    }

    #[test]
    fn focus_refreshes_are_throttled() {
        assert!(!should_refresh_usage_on_focus(
            NOW - USAGE_FOCUS_THROTTLE_MS + 1,
            NOW
        ));
        assert!(should_refresh_usage_on_focus(
            NOW - USAGE_FOCUS_THROTTLE_MS,
            NOW
        ));
    }

    #[test]
    fn agents_map_to_their_providers() {
        use UsageProvider::{Antigravity, Claude};
        for (id, providers) in [
            ("agy", &[Antigravity][..]),
            ("antigravity", &[Antigravity]),
            ("claude", &[Claude]),
            ("claude-cli", &[Claude]),
            ("claude_code", &[Claude]),
            ("orchestration", &[Claude, Antigravity]),
            ("unknown", &[]),
            ("", &[]),
        ] {
            assert_eq!(providers_from_agent_id(id), providers, "{id}");
        }
    }
}
