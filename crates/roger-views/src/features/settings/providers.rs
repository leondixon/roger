use super::presets::{self, Tiers};
use super::widgets::{column, fill, row, Field, View};
use super::{run, Section};
use roger_core::{
    FallbackProfile, IconKind, Secrecy, SettingsAction, SetupStep, UiAction,
};
use roger_kit::{ButtonVariant, MenuItem, Tone};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{
    AntigravityUsageResponse, IntegrationCheck, OrchRoutingFeedback, SettingsCommand, TaskCommand,
};
use roger_state::features::settings::{field, NumberSetting, NUMBERS};
use roger_state::logic::integrations::engine_setup::ready_engines;
use roger_state::logic::integrations::models::{format_compact_task_model_label, EffortLevel};
use roger_state::logic::integrations::permission_modes::permission_modes_for_agent;
use roger_state::logic::integrations::provider_limits::active_profile_banner;
use roger_state::logic::threads::age::format_relative_time;
use roger_state::logic::threads::routing_feedback::format_routing_tier_label;

struct Provider {
    entry: &'static str,
    integration: &'static str,
    agent: &'static str,
    bin: &'static str,
    login: &'static str,
    path_field: &'static str,
    permission_key: &'static str,
    quota_title: &'static str,
    icon: IconKind,
}

const PROVIDERS: [Provider; 2] = [
    Provider {
        entry: "provider-antigravity",
        integration: "antigravity",
        agent: "agy",
        bin: "Antigravity",
        login: "agy acp --login",
        path_field: field::ANTIGRAVITY_PATH,
        permission_key: "antigravity_permission_mode",
        quota_title: "Antigravity quota",
        icon: IconKind::Sparkle,
    },
    Provider {
        entry: "provider-claude",
        integration: "claude_code",
        agent: "claude",
        bin: "Claude Code",
        login: "claude auth login",
        path_field: field::CLAUDE_PATH,
        permission_key: "claude_permission_mode",
        quota_title: "Claude subscription quota",
        icon: IconKind::Cpu,
    },
];

fn status(check: Option<&IntegrationCheck>, provider: &Provider) -> (Tone, String) {
    let Some(check) = check else {
        return (Tone::Neutral, "Checking…".to_string());
    };
    if check.available {
        let label = match check.version.as_deref().filter(|v| !v.is_empty()) {
            Some(version) => format!("Connected · {version}"),
            None => "Connected".to_string(),
        };
        return (Tone::Success, label);
    }
    if check.binary_path.as_deref().unwrap_or_default().is_empty() {
        return (
            Tone::Neutral,
            format!("Not found · Install {}", provider.bin),
        );
    }
    let detail = check.detail.to_lowercase();
    let signed_out = ["sign in", "signed in", "log in", "login", "authenticat"];
    if signed_out.iter().any(|phrase| detail.contains(phrase)) {
        return (
            Tone::Neutral,
            format!("Not signed in · Run {}", provider.login),
        );
    }
    (Tone::Danger, "Error · See details".to_string())
}

fn patch(key: &str, value: impl Into<serde_json::Value>) -> UiAction {
    let patch = serde_json::Map::from_iter([(key.to_string(), value.into())]);
    SettingsAction::Patch(serde_json::Value::Object(patch)).into()
}

fn line(view: &View<'_>, title: &str, description: &str, control: Element) -> Element {
    row(16.0)
        .child(
            fill(2.0)
                .child(view.title(title))
                .child(view.detail(description)),
        )
        .child(control)
}

fn usage_box(view: &View<'_>, provider: &Provider) -> Option<Element> {
    let settings = &view.state.features.settings;
    let usage: &AntigravityUsageResponse = match provider.agent {
        "claude" => settings.claude_usage.as_ref()?,
        _ => settings.antigravity_usage.as_ref()?,
    };
    if !usage.available || usage.groups.is_empty() {
        return None;
    }
    let updating = view
        .state
        .is_loading(SettingsCommand::ClaudeUsage { refresh: true })
        || view
            .state
            .is_loading(SettingsCommand::AntigravityUsage { refresh: true });
    let refresh = format!("quota-refresh-{}", provider.agent);
    let button = if updating {
        view.disabled_button(&refresh, "Updating…", ButtonVariant::Ghost)
    } else {
        view.button(
            &refresh,
            "Refresh",
            ButtonVariant::Ghost,
            None,
            SettingsAction::LoadUsage { refresh: true },
        )
    };
    let mut quota = column(4.0)
        .with_test_id(format!("quota-{}", provider.agent))
        .with_label(provider.quota_title)
        .child(
            row(8.0)
                .child(fill(0.0).child(view.title(provider.quota_title)))
                .child(button),
        );
    for bucket in usage.groups.iter().flat_map(|group| &group.buckets) {
        quota = quota.child(
            row(8.0)
                .child(fill(0.0).child(view.detail(&bucket.name)))
                .child(view.detail(&format!("{}% left", bucket.remaining_pct.round()))),
        );
    }
    Some(quota)
}

fn card(view: &View<'_>, provider: &Provider) -> Element {
    let state = view.state;
    let data = &state.features.settings;
    let tested = data.integration_tests.get(provider.integration);
    let listed = data.integrations.as_ref().map(|all| match provider.agent {
        "claude" => &all.claude_code,
        _ => &all.antigravity,
    });
    let check = listed.or(tested);
    let (tone, label) = status(check, provider);
    let title = super::search::entry(provider.entry).label;

    let test = format!("provider-check-{}", provider.agent);
    let command = SettingsCommand::TestIntegration {
        integration: provider.integration.to_string(),
    };
    let button = if state.is_loading(command.clone()) {
        view.disabled_button(&test, "Checking…", ButtonVariant::Secondary)
    } else {
        view.button(
            &test,
            "Check again",
            ButtonVariant::Secondary,
            None,
            run(command),
        )
    }
    .with_label(format!("Check {title} connection"));

    let badge = view
        .badge(label.clone(), tone)
        .with_test_id(format!("provider-status-{}", provider.agent))
        .with_label(label);
    let mut card = view
        .card(&format!("provider-card-{}", provider.agent))
        .child(view.card_header(provider.icon, title, vec![badge, button]));
    if let Some(detail) = check.map(|c| c.detail.as_str()).filter(|d| !d.is_empty()) {
        card = card.child(view.muted(detail));
    }

    card = card.child(line(
        view,
        "CLI path",
        &format!("Leave empty to use {} from your PATH.", provider.agent),
        row(0.0)
            .with_style(LayoutStyle::row().w(240.0).shrink(0.0))
            .child(
                view.field(
                    Field::new(provider.path_field, "CLI path", provider.agent)
                        .submit(SettingsAction::SaveTypedFields),
                ),
            ),
    ));

    let model = state.provider_model(provider.agent);
    let shown = match model.family {
        Some(at) => model.families[at].label.clone(),
        None => model.saved.clone(),
    };
    let id = format!("provider-{}-model", provider.agent);
    card = card.child(line(
        view,
        "Default model",
        "Used when no routing tier names a model.",
        view.select(&id, "Default model", &shown, || {
            let item = |family: &str, name: &str, chosen: bool| {
                MenuItem::new(
                    format!("{id}-{family}"),
                    name,
                    SettingsAction::PickModelFamily {
                        agent: provider.agent.to_string(),
                        family: family.to_string(),
                    }
                    .into(),
                )
                .checked(chosen)
            };
            let custom = model.family.is_none() && !model.saved.is_empty();
            let custom = custom.then(|| {
                item(&model.saved, &model.saved, true).hint("Custom model ID")
            });
            let families = model.families.iter().enumerate();
            let families = families
                .map(|(at, family)| item(&family.key, &family.label, model.family == Some(at)));
            custom.into_iter().chain(families).collect()
        }),
    ));

    let efforts = model.family.map(|at| &model.families[at].supported_efforts);
    if let Some(efforts) = efforts.filter(|efforts| efforts.len() >= 2) {
        let chosen = model.effort.unwrap_or(EffortLevel::Medium);
        let id = format!("provider-{}-effort", provider.agent);
        card = card.child(line(
            view,
            "Default effort",
            "Reasoning effort used with this model.",
            view.select(&id, "Default effort", chosen.label(), || {
                efforts
                    .iter()
                    .map(|effort| {
                        MenuItem::new(
                            format!("{id}-{}", effort.id.as_str()),
                            effort.id.label(),
                            SettingsAction::PickModelEffort {
                                agent: provider.agent.to_string(),
                                effort: effort.id.as_str().to_string(),
                            }
                            .into(),
                        )
                        .checked(effort.id == chosen)
                    })
                    .collect()
            }),
        ));
    }

    let modes = permission_modes_for_agent(provider.agent, data.models.as_ref(), &state.agents);
    let saved = state.settings.as_ref().map_or("", |s| match provider.agent {
        "claude" => s.claude_permission_mode.as_str(),
        _ => s.antigravity_permission_mode.as_str(),
    });
    let wanted = if saved.is_empty() { "default" } else { saved };
    let current = modes.iter().find(|m| m.id.eq_ignore_ascii_case(wanted));
    let description = current
        .map(|m| m.description.as_str())
        .filter(|d| !d.is_empty())
        .unwrap_or("How often the agent asks before acting.");
    let id = format!("provider-{}-permission", provider.agent);
    card = card.child(line(
        view,
        "Permission mode",
        description,
        view.select(
            &id,
            "Permission mode",
            current.map_or(saved, |m| m.name.as_str()),
            || {
                modes
                    .iter()
                    .map(|mode| {
                        let item = MenuItem::new(
                            format!("{id}-{}", mode.id),
                            &mode.name,
                            patch(provider.permission_key, mode.id.clone()),
                        )
                        .checked(mode.id.eq_ignore_ascii_case(wanted));
                        item.hint(mode.description.as_str())
                    })
                    .collect()
            },
        ),
    ));
    card.children(usage_box(view, provider))
}

fn banner(view: &View<'_>, id: &str, text: &str, action: Element) -> Element {
    row(8.0)
        .with_test_id(id)
        .with_style(LayoutStyle::row().gap(8.0).p(9.0).shrink(0.0))
        .with_background(view.tokens.accent_soft)
        .with_radius(view.tokens.radius_md)
        .child(fill(0.0).child(view.status(text, view.tokens.text_primary)))
        .child(action)
}

fn open_setup(view: &View<'_>, id: &str) -> Element {
    view.button(
        id,
        "Open setup",
        ButtonVariant::Secondary,
        None,
        UiAction::OpenSetup(SetupStep::Engines),
    )
}

fn profile_tabs(view: &View<'_>, profile: FallbackProfile) -> Element {
    let limits = view.state.features.settings.provider_limits.as_ref();
    let active = limits.map(|l| l.active_profile.as_str());
    let tabs = [
        ("All available", "all", FallbackProfile::All),
        (
            "If Claude runs out",
            "claude_limit",
            FallbackProfile::ClaudeLimit,
        ),
        (
            "If Antigravity runs out",
            "antigravity_limit",
            FallbackProfile::AntigravityLimit,
        ),
    ];
    let labels = tabs.map(|(label, key, _)| {
        if active == Some(key) {
            format!("{label}, active now")
        } else {
            label.to_string()
        }
    });
    let options = tabs
        .iter()
        .zip(&labels)
        .map(|((_, _, value), label)| {
            (
                label.as_str(),
                *value,
                SettingsAction::SelectProfile(*value).into(),
            )
        })
        .collect();
    view.segmented("orch-profile", "Model profile", options, &profile)
}

fn profile_body(view: &View<'_>, profile: FallbackProfile) -> Element {
    let state = view.state;
    let (catalog, choices) = state.profile_tiers(profile);
    let pick = |pick| SettingsAction::PickTier { profile, pick }.into();
    if let Some(choices) = choices {
        let mut body = column(4.0).with_test_id("orch-tiers").with_label("Model tiers");
        if profile == FallbackProfile::All {
            let presets = state.model_presets(&choices.chat, &choices.modeling_3d);
            let apply = |id| SettingsAction::ApplyPreset(id).into();
            body = body.child(line(
                view,
                "Preset",
                "Switch all six model tiers at once, or save your current setup.",
                presets::picker(view, "orch-preset", &choices, &presets, &apply),
            ));
        }
        let tiers = Tiers {
            prefix: "orch",
            catalog: &catalog,
            choices: &choices,
            pick: &pick,
        };
        return body.children(tiers.rows(view));
    }
    if state.features.settings.provider_limits.is_some() {
        return row(8.0)
            .child(fill(0.0).child(view.detail(
                "No other engine is ready. Connect one to choose fallback models.",
            )))
            .child(open_setup(view, "orch-profile-open-setup"));
    }
    if state.is_loading(SettingsCommand::ProviderLimits {}) {
        return view.status("Loading fallback models…", view.tokens.text_secondary);
    }
    row(8.0)
        .child(fill(0.0).child(view.error("Couldn't load fallback models.")))
        .child(view.button(
            "orch-profile-retry",
            "Retry",
            ButtonVariant::Secondary,
            None,
            run(SettingsCommand::ProviderLimits {}),
        ))
}

fn orchestration(view: &View<'_>) -> Element {
    let state = view.state;
    let data = &state.features.settings;
    let settings = state.settings.as_ref();
    let auto_switch = settings.is_none_or(|s| s.auto_switch_on_provider_limit);
    let mut card = view.card("orchestration-card").child(view.card_header(
        IconKind::Layers,
        super::search::entry("provider-orchestration").label,
        vec![open_setup(view, "orch-open-setup")],
    ));
    card = card.child(view.detail(
        "Route each request to the right model tier, with fallback models for when Claude goes into credit usage or Antigravity runs out of quota.",
    ));
    card = card.child(line(
        view,
        "Auto-switch when a provider hits its limit",
        "Use your fallback models when Claude goes into credit usage (100% of its limit) or Antigravity runs out of quota, then switch back when it resets.",
        view.switch(
            "orch-auto-switch",
            "Auto-switch when a provider hits its limit",
            auto_switch,
            patch("auto_switch_on_provider_limit", !auto_switch),
        ),
    ));

    let setup = state.features.setup.status.as_ref();
    if setup.is_some_and(|status| ready_engines(&status.engines).len() < 2) {
        card = card.child(banner(
            view,
            "orch-second-engine",
            "Connect a second engine to use auto-switch.",
            open_setup(view, "orch-second-engine-open-setup"),
        ));
    }
    let limited = data
        .provider_limits
        .as_ref()
        .and_then(|l| active_profile_banner(l, state.now_ms, state.utc_offset_minutes));
    if let Some(text) = limited {
        let command = SettingsCommand::CheckProviderLimits {};
        let check = if state.is_loading(command.clone()) {
            view.disabled_button("orch-check-limits", "Check now", ButtonVariant::Secondary)
        } else {
            view.button(
                "orch-check-limits",
                "Check now",
                ButtonVariant::Secondary,
                None,
                run(command),
            )
        };
        card = card.child(banner(view, "orch-limit-banner", &text, check));
    }

    let profile = data.draft.profile;
    let mut bar = row(8.0).child(profile_tabs(view, profile)).child(fill(0.0));
    let (_, choices) = state.profile_tiers(profile);
    if profile != FallbackProfile::All && choices.is_some() {
        if state.fallback_customized(profile) {
            bar = bar
                .child(view.badge("Customized", Tone::Accent))
                .child(view.button(
                    "orch-reset-fallback",
                    "Reset to smart defaults",
                    ButtonVariant::Ghost,
                    None,
                    SettingsAction::ResetFallback(profile),
                ));
        } else {
            bar = bar.child(view.badge("Smart defaults", Tone::Muted));
        }
    }
    card = card.child(bar);
    if profile != FallbackProfile::All && !auto_switch {
        card = card.child(view.detail("Auto-switch is off. Turn it on to use these models."));
    }
    card.child(profile_body(view, profile))
        .child(refinements(view))
}

fn refinement(view: &View<'_>, item: &OrchRoutingFeedback) -> Element {
    let models = view.state.features.settings.models.as_ref();
    let short = |model: &str| {
        format_compact_task_model_label(model, models).map_or(model.to_string(), |d| d.label)
    };
    let mut from = short(&item.actual_model);
    if let Some(tier) = item.actual_tier.as_deref().filter(|t| !t.is_empty()) {
        let tier = match tier {
            "orchestrator_neon" => "build",
            "modeling_3d" => "3D",
            other => other,
        };
        from = format!("{from} ({tier})");
    }
    let expected_model = item.expected_model.as_deref().filter(|m| !m.is_empty());
    let to = match item.expected_tier.as_deref().filter(|t| !t.is_empty()) {
        Some(tier) => {
            let tier = format_routing_tier_label(tier);
            match expected_model {
                Some(model) => format!("{tier} · {}", short(model)),
                None => tier.to_string(),
            }
        }
        None => expected_model.map(short).unwrap_or_default(),
    };
    let mut route = format!("{from} → {to}");
    if let Some(project) = item.project_name.as_deref().filter(|p| !p.is_empty()) {
        route = format!("{route} · {project}");
    }
    let age = format_relative_time(
        &item.created_at,
        view.state.now_ms,
        view.state.utc_offset_minutes,
    );
    if !age.is_empty() {
        route = format!("{route} · {age}");
    }
    let prompt = if item.prompt_snippet.is_empty() {
        &item.task_title
    } else {
        &item.prompt_snippet
    };
    let mut text = fill(2.0)
        .child(view.title(&route))
        .child(view.detail(prompt));
    if !item.reason.is_empty() {
        text = text.child(view.muted(&format!("“{}”", item.reason)));
    }
    row(8.0)
        .with_test_id(format!("refinement-{}", item.id))
        .with_label(route)
        .child(text)
        .child(view.icon_button(
            &format!("refinement-delete-{}", item.id),
            &format!("Delete routing refinement for {}", item.task_title),
            IconKind::X,
            run(TaskCommand::DeleteRoutingFeedback {
                id: item.id.clone(),
            }),
        ))
}

fn refinements(view: &View<'_>) -> Element {
    let items = &view.state.features.settings.routing_feedback;
    let mut head = row(8.0)
        .child(Element::icon(IconKind::Flag, view.tokens.text_secondary, 13.0))
        .child(view.title("Routing refinements"))
        .child(view.badge(items.len().to_string(), Tone::Muted))
        .child(fill(0.0));
    if !items.is_empty() {
        if view.confirming("clear-refinements") {
            head = head
                .child(view.button(
                    "refinements-clear-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    None,
                    SettingsAction::Confirm(None),
                ))
                .child(view.button(
                    "refinements-clear-confirm",
                    "Confirm clear",
                    ButtonVariant::Danger,
                    None,
                    SettingsAction::ClearRoutingFeedback,
                ));
        } else {
            head = head.child(view.button(
                "refinements-clear",
                "Clear all",
                ButtonVariant::Ghost,
                None,
                SettingsAction::Confirm(Some("clear-refinements".to_string())),
            ));
        }
    }
    let mut block = column(8.0)
        .with_test_id("refinements")
        .with_label("Routing refinements")
        .child(head)
        .child(view.detail(
            "Saved from flagging threads. Injected into Roger’s dispatcher context so similar prompts route accurately.",
        ));
    if items.is_empty() {
        return block.child(view.muted(
            "No refinements yet. Right-click any thread in the Orchestrator Threads dock and choose “Flag wrong model…” to teach Roger.",
        ));
    }
    block = block.children(items.iter().map(|item| refinement(view, item)));
    block
}

fn number_row(view: &View<'_>, setting: &NumberSetting, title: &str, description: &str) -> Element {
    let value = match view.state.typed_text(setting.field) {
        Some(text) => text.to_string(),
        None => view.state.saved_number(setting).to_string(),
    };
    let input = view.field(
        Field::new(setting.field, title, "")
            .value(value)
            .secrecy(Secrecy::Open)
            .submit(SettingsAction::SaveTypedFields),
    );
    line(
        view,
        title,
        description,
        row(0.0)
            .with_style(LayoutStyle::row().w(84.0).shrink(0.0))
            .child(input),
    )
}

fn compute(view: &View<'_>) -> Element {
    let settings = view.state.settings.as_ref();
    let flag = |read: fn(&roger_protocol::AppSettings) -> bool, default: bool| {
        settings.map_or(default, read)
    };
    let caps = flag(|s| s.compute_caps_enabled, true);
    let auto_pause = flag(|s| s.compute_auto_pause_enabled, true);
    let toggle = |id: &str, title: &str, description: &str, key: &str, on: bool| {
        line(
            view,
            title,
            description,
            view.switch(id, title, on, patch(key, !on)),
        )
    };
    let mut card = view.card("compute-card").child(view.card_header(
        IconKind::Activity,
        super::search::entry("provider-compute").label,
        Vec::new(),
    ));
    card = card.child(toggle(
        "compute-caps",
        "Enable compute caps",
        "Queue new threads automatically when CPU, GPU, or RAM exceeds your configured ceiling.",
        "compute_caps_enabled",
        caps,
    ));
    let pause_title = "Auto-pause running threads";
    let pause_description = "Pause the newest running thread if CPU, GPU, or RAM stays over cap, and resume once headroom returns.";
    card = card.child(if caps {
        toggle(
            "compute-auto-pause",
            pause_title,
            pause_description,
            "compute_auto_pause_enabled",
            auto_pause,
        )
    } else {
        line(
            view,
            pause_title,
            pause_description,
            view.disabled_switch("compute-auto-pause", pause_title, auto_pause),
        )
    });
    let numbers = [
        (
            "CPU cap (%)",
            "Pause spawning when CPU usage meets or exceeds this percentage (20–100).",
        ),
        (
            "GPU cap (%)",
            "Pause spawning when GPU usage meets or exceeds this percentage (20–100).",
        ),
        (
            "RAM cap (%)",
            "Pause spawning when system memory usage meets or exceeds this percentage (20–100).",
        ),
        (
            "Max active threads",
            "Maximum number of threads allowed to run concurrently (1–16).",
        ),
        (
            "Builds and tests at once",
            "How many builds and test runs can go at the same time across all threads (1–8). Others wait their turn.",
        ),
        (
            "Put waiting agents to sleep (minutes)",
            "Free the memory of agents that have waited this long. Your next message wakes them. 0 keeps them awake (0–120).",
        ),
    ];
    for (setting, (title, description)) in NUMBERS.iter().zip(numbers) {
        card = card.child(number_row(view, setting, title, description));
    }

    let style = settings.map_or("", |s| s.performance_strip_style.as_str());
    let style = if style == "compact" { "compact" } else { "chips" };
    let options = [("3-Chip", "chips"), ("Compact", "compact")]
        .map(|(label, value)| (label, value, patch("performance_strip_style", value)));
    card = card.child(line(
        view,
        "Performance strip layout",
        "Choose between three metric chips or a compact single-row bar inside the Threads dock.",
        view.segmented(
            "perf-strip",
            "Performance strip layout",
            options.into(),
            &style,
        ),
    ));
    card = card.child(toggle(
        "compute-queue-paused",
        "Pause compute queue",
        "Hold all queued threads until you resume the queue or click Start now on a thread.",
        "compute_queue_paused",
        flag(|s| s.compute_queue_paused, false),
    ));
    card = card.child(toggle(
        "tm-autopilot",
        "Ticket Manager Auto-pilot",
        "Automatically pull and queue ready Linear tickets as compute slots open up.",
        "ticket_manager_autopilot",
        flag(|s| s.ticket_manager_autopilot, false),
    ));
    card.child(toggle(
        "tm-move-started",
        "Move started Linear tickets to In Progress",
        "Update Linear issue status to the team's first started state when a thread launches.",
        "ticket_manager_move_to_started",
        flag(|s| s.ticket_manager_move_to_started, false),
    ))
}

pub(super) fn build(view: &View<'_>) -> Section {
    let refreshing = view
        .state
        .is_loading(SettingsCommand::Models { refresh: true });
    let refresh = if refreshing {
        view.disabled_button("providers-refresh", "Refreshing…", ButtonVariant::Secondary)
    } else {
        view.button(
            "providers-refresh",
            "Refresh models",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            SettingsAction::RefreshProviders,
        )
    };
    let mut blocks: Vec<Element> = PROVIDERS
        .iter()
        .filter(|provider| view.show(provider.entry))
        .map(|provider| card(view, provider))
        .collect();
    if view.show("provider-orchestration") {
        blocks.push(orchestration(view));
    }
    if view.show("provider-compute") {
        blocks.push(compute(view));
    }
    Section {
        actions: vec![refresh],
        blocks,
    }
}
