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

/// `4:00 PM`, or `Thu 4:00 PM` when the reset is on another day in the user's time zone.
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

#[cfg(test)]
mod tests {
    use super::*;

    const OFFSET: i32 = -330;
    const TODAY: &str = "2026-12-23T21:30:00Z";
    const TOMORROW: &str = "2026-12-24T21:30:00Z";

    fn now() -> i64 {
        parse_iso_ms("2026-12-23T17:30:00Z").unwrap()
    }

    fn exhausted(resets_at: Option<&str>) -> ProviderLimitState {
        ProviderLimitState {
            exhausted: true,
            resets_at: resets_at.map(str::to_string),
            ..ProviderLimitState::default()
        }
    }

    fn status(active_profile: &str) -> ProviderLimitsStatus {
        ProviderLimitsStatus {
            auto_switch: true,
            active_profile: active_profile.to_string(),
            ..ProviderLimitsStatus::default()
        }
    }

    fn on_credits() -> ProviderLimitsStatus {
        ProviderLimitsStatus {
            claude: ProviderLimitState {
                in_credit_usage: true,
                ..exhausted(Some(TODAY))
            },
            ..status("claude_limit")
        }
    }

    fn agy_out() -> ProviderLimitsStatus {
        ProviderLimitsStatus {
            antigravity: exhausted(Some(TOMORROW)),
            ..status("antigravity_limit")
        }
    }

    fn toast(prev: &ProviderLimitsStatus, next: &ProviderLimitsStatus) -> Option<LimitToast> {
        limit_transition_toast(Some(prev), next, now(), OFFSET)
    }

    fn message(prev: &ProviderLimitsStatus, next: &ProviderLimitsStatus) -> String {
        toast(prev, next).unwrap().message
    }

    fn task(agent_id: &str, model: &str) -> OrchTask {
        OrchTask {
            agent_id: agent_id.to_string(),
            model: model.to_string(),
            ..OrchTask::default()
        }
    }

    #[test]
    fn a_reset_today_shows_only_the_time() {
        assert_eq!(
            format_limit_reset(Some(TODAY), now(), OFFSET).as_deref(),
            Some("4:00 PM")
        );
    }

    #[test]
    fn a_reset_on_another_day_names_the_weekday() {
        assert_eq!(
            format_limit_reset(Some(TOMORROW), now(), OFFSET).as_deref(),
            Some("Thu 4:00 PM")
        );
        assert_eq!(
            format_limit_reset(Some("2026-12-24T05:35:00Z"), now(), OFFSET).as_deref(),
            Some("Thu 12:05 AM")
        );
    }

    #[test]
    fn no_usable_reset_time_shows_nothing() {
        for raw in [None, Some("soon"), Some("2026-12-23T17:29:59Z")] {
            assert_eq!(format_limit_reset(raw, now(), OFFSET), None);
        }
    }

    #[test]
    fn the_first_status_is_not_announced() {
        assert_eq!(
            limit_transition_toast(None, &on_credits(), now(), OFFSET),
            None
        );
    }

    #[test]
    fn credit_usage_announces_the_fallback_once() {
        assert_eq!(
            toast(&status("all"), &on_credits()),
            Some(LimitToast {
                message: "Claude is on credits. Using your fallback models until 4:00 PM."
                    .to_string(),
                variant: LimitToastVariant::Info,
            })
        );
        assert_eq!(toast(&on_credits(), &on_credits()), None);
    }

    #[test]
    fn a_hard_limit_without_a_reset_promises_no_time() {
        let next = ProviderLimitsStatus {
            claude: exhausted(None),
            ..status("claude_limit")
        };
        assert_eq!(
            message(&status("all"), &next),
            "Claude hit its limit. Using your fallback models."
        );
    }

    #[test]
    fn antigravity_is_named_when_it_runs_out() {
        assert_eq!(
            message(&status("all"), &agy_out()),
            "Antigravity is out of quota. Using your fallback models until Thu 4:00 PM."
        );
    }

    #[test]
    fn a_cleared_limit_announces_the_reset() {
        assert_eq!(
            toast(&on_credits(), &status("all")),
            Some(LimitToast {
                message: "Claude quota reset. Back to your default models.".to_string(),
                variant: LimitToastVariant::Success,
            })
        );
        assert_eq!(
            message(&agy_out(), &status("all")),
            "Antigravity quota reset. Back to your default models."
        );
    }

    #[test]
    fn turning_auto_switch_off_claims_no_reset() {
        let cleared = ProviderLimitsStatus {
            auto_switch: false,
            ..status("all")
        };
        let still_out = ProviderLimitsStatus {
            claude: exhausted(None),
            ..cleared.clone()
        };
        assert_eq!(toast(&on_credits(), &still_out), None);
        assert_eq!(toast(&on_credits(), &cleared), None);
    }

    #[test]
    fn nothing_left_to_take_over_warns_once() {
        let both = ProviderLimitsStatus {
            all_exhausted: true,
            claude: exhausted(None),
            antigravity: exhausted(None),
            ..status("all")
        };
        assert_eq!(
            toast(&on_credits(), &both),
            Some(LimitToast {
                message: "Claude and Antigravity are both at their limits.".to_string(),
                variant: LimitToastVariant::Warning,
            })
        );
        assert_eq!(toast(&both, &both), None);
        let only = ProviderLimitsStatus {
            all_exhausted: true,
            antigravity: exhausted(None),
            ..status("all")
        };
        assert_eq!(
            message(&status("all"), &only),
            "Antigravity is at its limit and no other engine is ready."
        );
    }

    #[test]
    fn the_banner_says_why_and_until_when() {
        assert_eq!(
            active_profile_banner(&on_credits(), now(), OFFSET).as_deref(),
            Some(
                "Active now: using “If Claude runs out” models until 4:00 PM. Claude is on credits."
            )
        );
        assert_eq!(
            active_limit_reason(&agy_out()),
            Some("Antigravity is out of quota")
        );
    }

    #[test]
    fn the_default_profile_has_no_banner() {
        assert_eq!(active_profile_banner(&status("all"), now(), OFFSET), None);
        assert_eq!(active_limit_reason(&status("all")), None);
    }

    #[test]
    fn a_stand_in_names_the_preferred_model() {
        assert_eq!(
            with_standing_in_note("Sonnet", Some("claude-opus-4-1"), None),
            "Sonnet · Standing in for Claude Opus 4.1"
        );
        assert_eq!(with_standing_in_note("Sonnet", None, None), "Sonnet");
    }

    #[test]
    fn a_mixed_team_counts_its_writer_and_its_lead() {
        let team = task("claude", "orchestrator:opus-high+gemini-helium-high");
        assert!(uses_limited_provider(&status("antigravity_limit"), &team));
        assert!(uses_limited_provider(&status("claude_limit"), &team));
    }

    #[test]
    fn the_other_engine_or_no_limit_does_not_count() {
        assert!(!uses_limited_provider(
            &status("antigravity_limit"),
            &task("claude", "opus-high")
        ));
        assert!(!uses_limited_provider(
            &status("all"),
            &task("agy", "gemini-helium-high")
        ));
    }
}
