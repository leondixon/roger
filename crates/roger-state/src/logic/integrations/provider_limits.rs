use super::build_team::{team_agents, ANTIGRAVITY_AGENT, CLAUDE_AGENT};
use super::dates::{civil_from_ms, parse_iso_ms, DAY_MS, MINUTE_MS};
use super::models::format_task_model_label;
use super::provider_usage::UsageProvider;
use super::text::{non_empty, trimmed};
use roger_protocol::{
    IntegrationsModelsResponse, OrchTask, ProviderLimitState, ProviderLimitsStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitToastVariant {
    Info,
    Success,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitToast {
    pub message: String,
    pub variant: LimitToastVariant,
}

fn limited_provider(status: &ProviderLimitsStatus) -> Option<UsageProvider> {
    match status.active_profile.as_str() {
        "claude_limit" => Some(UsageProvider::Claude),
        "antigravity_limit" => Some(UsageProvider::Antigravity),
        _ => None,
    }
}

fn limit_state(status: &ProviderLimitsStatus, provider: UsageProvider) -> &ProviderLimitState {
    match provider {
        UsageProvider::Claude => &status.claude,
        UsageProvider::Antigravity => &status.antigravity,
    }
}

fn limit_phrase(status: &ProviderLimitsStatus, provider: UsageProvider) -> &'static str {
    match provider {
        UsageProvider::Antigravity => "Antigravity is out of quota",
        UsageProvider::Claude if status.claude.in_credit_usage => "Claude is on credits",
        UsageProvider::Claude => "Claude hit its limit",
    }
}

pub fn active_limit_reason(status: &ProviderLimitsStatus) -> Option<&'static str> {
    limited_provider(status).map(|provider| limit_phrase(status, provider))
}

pub fn format_limit_reset(
    resets_at: Option<&str>,
    now_ms: i64,
    utc_offset_minutes: i32,
) -> Option<String> {
    let reset_ms = resets_at.and_then(parse_iso_ms).filter(|ms| *ms > now_ms)?;
    let offset = i64::from(utc_offset_minutes) * MINUTE_MS;
    let (reset_local, now_local) = (reset_ms + offset, now_ms + offset);
    let reset = civil_from_ms(reset_local);
    let time = format!(
        "{}:{:02} {}",
        (reset.hour + 11) % 12 + 1,
        reset.minute,
        if reset.hour < 12 { "AM" } else { "PM" }
    );
    if reset_local.div_euclid(DAY_MS) == now_local.div_euclid(DAY_MS) {
        return Some(time);
    }
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    Some(format!("{} {time}", WEEKDAYS[reset.weekday]))
}

fn until_reset(
    status: &ProviderLimitsStatus,
    provider: UsageProvider,
    now_ms: i64,
    utc_offset_minutes: i32,
) -> String {
    let resets_at = limit_state(status, provider).resets_at.as_deref();
    format_limit_reset(resets_at, now_ms, utc_offset_minutes)
        .map(|reset| format!(" until {reset}"))
        .unwrap_or_default()
}

fn all_exhausted_message(status: &ProviderLimitsStatus) -> String {
    let provider = match (status.claude.exhausted, status.antigravity.exhausted) {
        (true, true) => return "Claude and Antigravity are both at their limits.".to_string(),
        (_, true) => UsageProvider::Antigravity,
        _ => UsageProvider::Claude,
    };
    format!(
        "{} is at its limit and no other engine is ready.",
        provider.label()
    )
}

pub fn limit_transition_toast(
    prev: Option<&ProviderLimitsStatus>,
    next: &ProviderLimitsStatus,
    now_ms: i64,
    utc_offset_minutes: i32,
) -> Option<LimitToast> {
    let prev = prev?;
    if next.all_exhausted {
        return (!prev.all_exhausted).then(|| LimitToast {
            message: all_exhausted_message(next),
            variant: LimitToastVariant::Warning,
        });
    }
    if next.active_profile == prev.active_profile {
        return None;
    }
    if let Some(provider) = limited_provider(next) {
        return Some(LimitToast {
            message: format!(
                "{}. Using your fallback models{}.",
                limit_phrase(next, provider),
                until_reset(next, provider, now_ms, utc_offset_minutes)
            ),
            variant: LimitToastVariant::Info,
        });
    }
    let previous = limited_provider(prev)?;
    (next.auto_switch && !limit_state(next, previous).exhausted).then(|| LimitToast {
        message: format!(
            "{} quota reset. Back to your default models.",
            previous.label()
        ),
        variant: LimitToastVariant::Success,
    })
}

pub fn active_profile_banner(
    status: &ProviderLimitsStatus,
    now_ms: i64,
    utc_offset_minutes: i32,
) -> Option<String> {
    if status.all_exhausted {
        return Some(all_exhausted_message(status));
    }
    let provider = limited_provider(status)?;
    Some(format!(
        "Active now: using “If {} runs out” models{}. {}.",
        provider.label(),
        until_reset(status, provider, now_ms, utc_offset_minutes),
        limit_phrase(status, provider)
    ))
}

pub fn with_standing_in_note(
    title: &str,
    preferred_model: Option<&str>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> String {
    let Some(preferred) = trimmed(preferred_model) else {
        return title.to_string();
    };
    let label = format_task_model_label(preferred, provider_models);
    format!(
        "{title} · Standing in for {}",
        non_empty(&label).unwrap_or(preferred)
    )
}

pub fn uses_limited_provider(status: &ProviderLimitsStatus, task: &OrchTask) -> bool {
    let agent = match limited_provider(status) {
        Some(UsageProvider::Claude) => CLAUDE_AGENT,
        Some(UsageProvider::Antigravity) => ANTIGRAVITY_AGENT,
        None => return false,
    };
    team_agents(&task.agent_id, &task.model).contains(&agent)
}
