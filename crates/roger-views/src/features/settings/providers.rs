use super::presets::{self, Tiers};
use super::widgets::{column, fill, row, wrapping_row, BtnSize, Field, Segment, View};
use super::{run, Section};
use roger_core::{
    Border, Color, Edges, FallbackProfile, FontWeight, IconKind, Role, Secrecy, SettingsAction,
    SetupStep, ThemeMode, UiAction,
};
use roger_kit::{divider, label, split_wrapping_row, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    AntigravityUsageResponse, IntegrationCheck, OrchRoutingFeedback, SettingsCommand, TaskCommand,
};
use roger_state::features::settings::{field, NumberSetting, NUMBERS};
use roger_state::logic::integrations::engine_setup::{
    build_tier_picker, ready_engines, TierCatalog, TierId,
};
use roger_state::logic::integrations::models::{format_compact_task_model_label, EffortLevel};
use roger_state::logic::integrations::permission_modes::permission_modes_for_agent;
use roger_state::logic::integrations::provider_limits::active_profile_banner;
use roger_state::logic::threads::age::format_relative_time;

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
        bin: "agy",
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
        bin: "claude",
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
    view.setting_custom(title, description, control, true)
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
        view.disabled_button_sized(&refresh, "Updating…", ButtonVariant::Ghost, BtnSize::Xs, false)
    } else {
        view.button_xs(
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
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(8.0, 0.0, 0.0, 0.0))
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            row(8.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(fill(0.0).child(
                    label(
                        provider.quota_title,
                        12.0,
                        FontWeight::Medium,
                        view.tokens.text_secondary,
                    )
                    .ellipsis(),
                ))
                .child(button),
        );
    for bucket in usage.groups.iter().flat_map(|group| &group.buckets) {
        quota = quota.child(
            row(8.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(fill(0.0).child(
                    label(
                        &bucket.name,
                        12.0,
                        FontWeight::Regular,
                        view.tokens.text_primary,
                    )
                    .ellipsis(),
                ))
                .child(
                    label(
                        format!("{}% left", bucket.remaining_pct.round()),
                        12.0,
                        FontWeight::Regular,
                        view.tokens.text_primary,
                    )
                    .with_style(LayoutStyle::default().shrink(0.0)),
                ),
        );
    }
    Some(
        column(0.0)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(view.tokens))
            .child(quota),
    )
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
    let (tone, badge_label) = status(check, provider);
    let title = super::search::entry(provider.entry).label;

    let test = format!("provider-check-{}", provider.agent);
    let command = SettingsCommand::TestIntegration {
        integration: provider.integration.to_string(),
    };
    let button = if state.is_loading(command.clone()) {
        view.disabled_button_sized(&test, "Checking…", ButtonVariant::Secondary, BtnSize::Sm, true)
    } else {
        view.card_button(
            &test,
            "Check again",
            ButtonVariant::Secondary,
            None,
            run(command),
        )
    }
    .with_label(format!("Check {title} connection"));

    let badge = view
        .status_badge(tone, badge_label.clone())
        .with_test_id(format!("provider-status-{}", provider.agent))
        .with_label(badge_label);
    let header = view.card_header_titled(
        provider.icon,
        view.text_lh(
            title,
            13.5,
            FontWeight::SemiBold,
            1.45,
            view.tokens.text_strong,
        )
        .ellipsis(),
        vec![badge],
        vec![button],
    );
    let mut card = view
        .card(&format!("provider-card-{}", provider.agent))
        .child(header);
    if let Some(detail) = check.map(|c| c.detail.as_str()).filter(|d| !d.is_empty()) {
        card = card.child(view.card_detail(detail));
    }

    let mut rows = Vec::new();
    rows.push(view.setting_custom_desc(
        "CLI path",
        view.card_detail_code(&[
            ("Leave empty to use ", false),
            (provider.agent, true),
            (" from your PATH.", false),
        ]),
        row(0.0)
            .with_style(
                LayoutStyle::row()
                    .w(240.0)
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(0.0),
            )
            .child(
                view.field(
                    Field::new(provider.path_field, "CLI path", provider.agent)
                        .submit(SettingsAction::SaveTypedFields),
                ),
            ),
        true,
    ));

    let model = state.provider_model(provider.agent);
    let shown = match model.family {
        Some(at) => model.families[at].label.clone(),
        None => model.saved.clone(),
    };
    let id = format!("provider-{}-model", provider.agent);
    rows.push(line(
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
        rows.push(line(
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
    rows.push(line(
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
    card.child(view.rows(rows)).children(usage_box(view, provider))
}

fn open_setup_card(view: &View<'_>, id: &str) -> Element {
    view.card_button(
        id,
        "Open setup",
        ButtonVariant::Secondary,
        None,
        UiAction::OpenSetup(SetupStep::Engines),
    )
}

fn open_setup_xs(view: &View<'_>, id: &str) -> Element {
    view.card_button_xs(
        id,
        "Open setup",
        ButtonVariant::Secondary,
        None,
        UiAction::OpenSetup(SetupStep::Engines),
    )
}

fn profile_tabs(view: &View<'_>, profile: FallbackProfile) -> Element {
    let tokens = view.tokens;
    let limits = view.state.features.settings.provider_limits.as_ref();
    let active = limits.map(|l| l.active_profile.as_str());
    let all_exhausted = limits.is_some_and(|l| l.all_exhausted);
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
    let options = tabs
        .into_iter()
        .map(|(text, key, value)| {
            let mut seg = Segment::new(text, value, SettingsAction::SelectProfile(value).into());
            if active == Some(key) {
                let dot = if key == "all" && !all_exhausted {
                    tokens.success
                } else {
                    tokens.warning
                };
                seg = seg.dot(dot).aria_label(format!("{text}, active now"));
            }
            seg
        })
        .collect();
    view.segmented_rich("orch-profile", "Model profile", options, &profile, false)
}

fn profile_body(view: &View<'_>, profile: FallbackProfile) -> Element {
    let state = view.state;
    let (catalog, choices) = state.profile_tiers(profile);
    let pick = |pick| SettingsAction::PickTier { profile, pick }.into();
    if let Some(choices) = choices {
        let mut items = Vec::new();
        if profile == FallbackProfile::All {
            let presets = state.model_presets();
            let apply = |id| SettingsAction::ApplyPreset(id).into();
            items.push(line(
                view,
                "Preset",
                "Switch all routing slots at once, or save your current setup.",
                presets::picker(view, "orch-preset", &choices, &presets, &apply),
            ));
        }
        let tiers = Tiers {
            prefix: "orch",
            catalog: &catalog,
            choices: &choices,
            pick: &pick,
        };
        items.extend(tiers.rows(view));
        return view
            .rows(items)
            .with_test_id("orch-tiers")
            .with_label("Model tiers");
    }
    if state.features.settings.provider_limits.is_some() {
        return row(8.0)
            .with_style(LayoutStyle::row().w_full().py(12.0).gap(8.0).align(Align::Center))
            .child(fill(0.0).child(view.muted(
                "No other engine is ready. Connect one to choose fallback models.",
            )))
            .child(open_setup_xs(view, "orch-profile-open-setup"));
    }
    if state.is_loading(SettingsCommand::ProviderLimits {}) {
        return view.status("Loading fallback models…", view.tokens.text_muted);
    }
    row(8.0)
        .with_style(LayoutStyle::row().w_full().py(12.0).gap(8.0).align(Align::Center))
        .child(fill(0.0).child(view.muted("Couldn't load fallback models.")))
        .child(view.card_button_xs(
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
        vec![open_setup_card(view, "orch-open-setup")],
    ));
    card = card.child(view.muted(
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
        card = card.child(
            view.banner_simple(
                Tone::Accent,
                "Connect a second engine to use auto-switch.",
                Some(open_setup_xs(view, "orch-second-engine-open-setup")),
            )
            .with_test_id("orch-second-engine"),
        );
    }
    let limited = data
        .provider_limits
        .as_ref()
        .and_then(|l| active_profile_banner(l, state.now_ms, state.utc_offset_minutes));
    if let Some(text) = limited {
        let command = SettingsCommand::CheckProviderLimits {};
        let check = if state.is_loading(command.clone()) {
            view.disabled_button_sized(
                "orch-check-limits",
                "Check now",
                ButtonVariant::Secondary,
                BtnSize::Xs,
                true,
            )
        } else {
            view.card_button_xs(
                "orch-check-limits",
                "Check now",
                ButtonVariant::Secondary,
                None,
                run(command),
            )
        };
        card = card.child(
            view.banner_simple(Tone::Warning, &text, Some(check))
                .with_test_id("orch-limit-banner"),
        );
    }

    let profile = data.draft.profile;
    let mut bar = split_wrapping_row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(10.0, 0.0, 0.0, 0.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(profile_tabs(view, profile));
    let (_, choices) = state.profile_tiers(profile);
    if profile != FallbackProfile::All && choices.is_some() {
        if state.fallback_customized(profile) {
            bar = bar.child(
                wrapping_row(6.0)
                    .child(view.badge("Customized", Tone::Accent))
                    .child(view.button_xs(
                        "orch-reset-fallback",
                        "Reset to smart defaults",
                        ButtonVariant::Ghost,
                        None,
                        SettingsAction::ResetFallback(profile),
                    )),
            );
        } else {
            bar = bar.child(view.badge("Smart defaults", Tone::Muted));
        }
    }
    card = card.child(divider(view.tokens)).child(bar);
    if profile != FallbackProfile::All && !auto_switch {
        card = card.child(view.muted("Auto-switch is off. Turn it on to use these models."));
    }
    card.child(profile_body(view, profile))
        .child(work_type_index(view, profile))
        .child(refinements(view))
}

fn slot_model_label(
    slot: roger_protocol::RoutingSlot,
    choices: Option<&roger_protocol::TierChoices>,
    catalog: &TierCatalog,
    models: Option<&roger_protocol::IntegrationsModelsResponse>,
) -> Option<(String, String)> {
    let choices = choices?;
    let tier = TierId::from_routing_slot(slot);
    let choice = tier.choice(choices);
    let raw_model = choice.model.trim();
    if raw_model.is_empty() {
        return None;
    }
    let picker = build_tier_picker(tier, choice, catalog);
    let base = picker
        .options
        .iter()
        .find(|o| o.id == picker.value)
        .map(|o| o.name.as_str())
        .filter(|name| !name.is_empty());
    let label = match (base, picker.effort) {
        (Some(name), Some(effort)) => format!("{name} ({})", effort.label()),
        (Some(name), None) => name.to_string(),
        (None, _) => format_compact_task_model_label(raw_model, models)
            .map_or_else(|| raw_model.to_string(), |d| d.label),
    };
    Some((label, raw_model.to_string()))
}

fn work_type_index(view: &View<'_>, profile: FallbackProfile) -> Element {
    let tokens = view.tokens;
    let overrides = view
        .state
        .settings
        .as_ref()
        .map(|s| s.work_type_index_overrides.clone())
        .unwrap_or_default();
    let entries = roger_protocol::merged_work_type_index(&overrides);
    let (catalog, choices) = match view.state.profile_tiers(profile) {
        (catalog, Some(choices)) => (catalog, Some(choices)),
        _ => view.state.profile_tiers(FallbackProfile::All),
    };
    let models = view.state.features.settings.models.as_ref();
    let mut rows = column(6.0).with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    for slot in roger_protocol::RoutingSlot::WORKER_SLOTS {
        let (slot_fg, slot_bg_tint) =
            crate::features::routing_badge::slot_chip_colors(slot, tokens);
        let slot_entries: Vec<_> = entries.iter().filter(|entry| entry.slot == slot).collect();
        let mut slug_wrap = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .wrapping()
                .align(Align::Center),
        );
        for entry in slot_entries {
            let color =
                crate::features::routing_badge::work_type_color(&entry.slug, Some(entry.slot), tokens);
            let display = if entry.builtin {
                entry.slug.clone()
            } else {
                format!("{}*", entry.slug)
            };
            let modified = entry.builtin && overrides.is_builtin_modified(&entry.slug);
            if modified {
                let reset_id = format!("work-type-reset-{}", entry.slug);
                let item = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .child(label(display, 11.0, FontWeight::Medium, color))
                    .child(view.button_xs(
                        &reset_id,
                        "Reset",
                        ButtonVariant::Ghost,
                        None,
                        SettingsAction::ResetBuiltinWorkType(entry.slug.clone()),
                    ));
                slug_wrap = slug_wrap.child(item);
            } else {
                slug_wrap = slug_wrap.child(
                    label(display, 11.0, FontWeight::Medium, color)
                        .with_style(LayoutStyle::default().shrink(0.0)),
                );
            }
        }
        let model_info = slot_model_label(slot, choices.as_ref(), &catalog, models);
        let slot_badge = Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .min_w(72.0)
                    .padding(Edges::xy(6.0, 1.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(slot_bg_tint)
            .with_radius(4.0)
            .child(label(slot.label(), 10.5, FontWeight::SemiBold, slot_fg));
        let mut slot_head = row(6.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .wrapping()
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(slot_badge);
        let row_label = match &model_info {
            Some((model_label, raw_model)) => {
                slot_head = slot_head
                    .child(
                        label("·", 10.5, FontWeight::Regular, tokens.text_muted)
                            .with_style(LayoutStyle::default().shrink(0.0)),
                    )
                    .child(
                        label(model_label, 11.0, FontWeight::Medium, tokens.text_secondary)
                            .with_test_id(format!("work-type-slot-model-{}", slot.as_str()))
                            .with_tooltip(raw_model.clone())
                            .ellipsis(),
                    );
                format!("{} · {model_label}", slot.label())
            }
            None => slot.label().to_string(),
        };
        rows = rows.child(
            column(5.0)
                .with_test_id(format!("work-type-slot-{}", slot.as_str()))
                .with_label(row_label)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(10.0, 7.0))
                        .gap(5.0)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .with_background(slot_bg(tokens))
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(slot_head)
                .child(slug_wrap),
        );
    }
    let count_pill = Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .min_w(18.0)
                .h(17.0)
                .px(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_hover)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(label(
            entries.len().to_string(),
            10.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ));
    let head = row(6.0)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center).shrink(0.0))
        .child(Element::icon(IconKind::Layers, tokens.accent_text, 13.0))
        .child(label(
            "Work type index",
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(count_pill);
    let block = column(8.0)
        .with_test_id("work-type-index")
        .with_label("Work type index")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(12.0, 0.0, 0.0, 0.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .child(head)
        .child(view.muted(
            "Active work types routed to each abstract slot. Slugs marked * are custom overrides.",
        ))
        .child(rows);
    column(0.0)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(10.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        )
        .child(divider(tokens))
        .child(block)
}

fn slot_bg(tokens: &roger_core::ResolvedTokens) -> Color {
    match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.04),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.045),
    }
}

fn refinement(view: &View<'_>, item: &OrchRoutingFeedback) -> Element {
    let tokens = view.tokens;
    let models = view.state.features.settings.models.as_ref();
    let default_overrides = roger_protocol::WorkTypeIndexOverrides::default();
    let overrides = view
        .state
        .settings
        .as_ref()
        .map_or(&default_overrides, |s| &s.work_type_index_overrides);
    let short = |model: &str| {
        format_compact_task_model_label(model, models).map_or(model.to_string(), |d| d.label)
    };
    let from_model = short(&item.actual_model);
    let from = roger_protocol::format_routing_badge(
        item.actual_slot,
        item.actual_work_type.as_deref(),
        &from_model,
    );
    let from_parts = roger_protocol::routing_badge_parts(
        item.actual_slot,
        item.actual_work_type.as_deref(),
        &from_model,
        overrides,
    );
    let expected_model = item
        .expected_model
        .as_deref()
        .filter(|m| !m.is_empty())
        .map(short)
        .unwrap_or_default();
    let to_parts = roger_protocol::routing_badge_parts(
        item.expected_slot,
        item.expected_work_type.as_deref(),
        &expected_model,
        overrides,
    );
    let to = roger_protocol::format_routing_badge(
        to_parts.slot,
        to_parts.work_type.as_deref(),
        &to_parts.model_label,
    );
    let from_tip = item.actual_model.clone();
    let to_tip = item
        .expected_model
        .clone()
        .unwrap_or_else(|| to.clone());
    let mut route_label = format!("{from} → {to}");
    let mut route_row = wrapping_row(5.0)
        .child(
            crate::features::routing_badge::classification_badge(
                &from_parts,
                tokens,
                crate::features::routing_badge::BadgeSize::Regular,
            )
            .with_tooltip(from_tip),
        )
        .child(label("→", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(
            crate::features::routing_badge::classification_badge(
                &to_parts,
                tokens,
                crate::features::routing_badge::BadgeSize::Regular,
            )
            .with_tooltip(to_tip),
        );
    if let Some(project) = item.project_name.as_deref().filter(|p| !p.is_empty()) {
        route_label = format!("{route_label} · {project}");
        route_row = route_row.child(
            label(
                format!("· {project}"),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    }
    let age = format_relative_time(
        &item.created_at,
        view.state.now_ms,
        view.state.utc_offset_minutes,
    );
    if !age.is_empty() {
        route_label = format!("{route_label} · {age}");
        route_row = route_row.child(
            label(
                format!("· {age}"),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    }
    let prompt = if item.prompt_snippet.is_empty() {
        &item.task_title
    } else {
        &item.prompt_snippet
    };
    let mut text = fill(4.0)
        .child(route_row)
        .child(
            view.text(prompt, 12.0, FontWeight::Medium, tokens.text_primary)
                .with_tooltip(prompt.clone()),
        );
    if !item.reason.is_empty() {
        text = text.child(view.detail(&format!("“{}”", item.reason)));
    }
    let row_id = format!("refinement-{}", item.id);
    let hovered = view.ctx.ui.is_hovered(&row_id);
    let deleting = view.state.is_loading(TaskCommand::DeleteRoutingFeedback {
        id: item.id.clone(),
    });
    let mut del_btn = view.danger_icon_button(
        &format!("refinement-delete-{}", item.id),
        &format!("Delete routing refinement for {}", item.task_title),
        IconKind::Trash2,
        run(TaskCommand::DeleteRoutingFeedback {
            id: item.id.clone(),
        }),
    );
    if deleting {
        del_btn = del_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    row(10.0)
        .with_test_id(row_id)
        .with_label(route_label)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(11.0, 9.0))
                .gap(10.0)
                .align(Align::Start)
                .min_w(0.0)
                .shrink(0.0),
        )
        .with_background(slot_bg(tokens))
        .with_border(Border::new(
            1.0,
            if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_md)
        .child(text)
        .child(del_btn)
}

fn refinements(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let items = &view.state.features.settings.routing_feedback;
    let count_pill = Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .min_w(18.0)
                .h(17.0)
                .px(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_hover)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(label(
            items.len().to_string(),
            10.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ));
    let head_left = wrapping_row(6.0)
        .child(Element::icon(IconKind::Flag, tokens.spark, 13.0))
        .child(
            label(
                "Routing refinements",
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
        .child(count_pill);
    let mut head = split_wrapping_row(6.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(head_left);
    if !items.is_empty() {
        let clearing = view.state.is_loading(TaskCommand::ClearRoutingFeedback {});
        if view.confirming("clear-refinements") {
            let mut confirm_btn = view.button_xs(
                "refinements-clear-confirm",
                if clearing { "Clearing…" } else { "Confirm clear" },
                ButtonVariant::Danger,
                None,
                SettingsAction::ClearRoutingFeedback,
            );
            if clearing {
                confirm_btn = confirm_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
            }
            head = head.child(
                wrapping_row(6.0)
                    .child(
                        view.button_xs(
                            "refinements-clear-cancel",
                            "Cancel",
                            ButtonVariant::Ghost,
                            None,
                            SettingsAction::Confirm(None),
                        )
                        .with_disabled(clearing),
                    )
                    .child(confirm_btn),
            );
        } else {
            head = head.child(
                wrapping_row(6.0).child(
                    view.button_xs(
                        "refinements-clear",
                        "Clear all",
                        ButtonVariant::Ghost,
                        None,
                        SettingsAction::Confirm(Some("clear-refinements".to_string())),
                    )
                    .with_disabled(clearing),
                ),
            );
        }
    }
    let mut block = column(8.0)
        .with_test_id("refinements")
        .with_label("Routing refinements")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(12.0, 0.0, 0.0, 0.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .child(head)
        .child(view.muted(
            "Saved from flagging threads. Injected into Roger’s dispatcher context so similar prompts route accurately.",
        ));
    if items.is_empty() {
        block = block.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(12.0, 10.0))
                        .shrink(0.0),
                )
                .with_background(slot_bg(tokens))
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(roger_kit::paragraph(
                    "No refinements yet. Right-click any thread in the Orchestrator Threads dock and choose “Flag wrong model…” to teach Roger.",
                    11.0,
                    tokens.text_muted,
                    1.45,
                )),
        );
    } else {
        block = block.child(
            column(6.0)
                .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                .children(items.iter().map(|item| refinement(view, item))),
        );
    }
    column(0.0)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(10.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        )
        .child(divider(tokens))
        .child(block)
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
            .align_right()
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
    let mut rows = Vec::new();
    rows.push(toggle(
        "compute-caps",
        "Enable compute caps",
        "Queue new threads automatically when CPU, GPU, or RAM exceeds your configured ceiling.",
        "compute_caps_enabled",
        caps,
    ));
    let pause_title = "Auto-pause running threads";
    let pause_description = "Pause the newest running thread if CPU, GPU, or RAM stays over cap, and resume once headroom returns.";
    rows.push(if caps {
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
        rows.push(number_row(view, setting, title, description));
    }

    let style = settings.map_or("", |s| s.performance_strip_style.as_str());
    let style = if style == "compact" { "compact" } else { "chips" };
    let options = [("3-Chip", "chips"), ("Compact", "compact")]
        .map(|(label, value)| (label, value, patch("performance_strip_style", value)));
    rows.push(line(
        view,
        "Performance strip layout",
        "Choose between three metric chips or a compact single-row bar inside the Threads dock.",
        view.segmented_xs(
            "perf-strip",
            "Performance strip layout",
            options.into(),
            &style,
        ),
    ));
    rows.push(toggle(
        "compute-queue-paused",
        "Pause compute queue",
        "Hold all queued threads until you resume the queue or click Start now on a thread.",
        "compute_queue_paused",
        flag(|s| s.compute_queue_paused, false),
    ));
    rows.push(toggle(
        "tm-autopilot",
        "Ticket Manager Auto-pilot",
        "Automatically pull and queue ready Linear tickets as compute slots open up.",
        "ticket_manager_autopilot",
        flag(|s| s.ticket_manager_autopilot, false),
    ));
    rows.push(toggle(
        "tm-move-started",
        "Move started Linear tickets to In Progress",
        "Update Linear issue status to the team's first started state when a thread launches.",
        "ticket_manager_move_to_started",
        flag(|s| s.ticket_manager_move_to_started, false),
    ));
    view.card("compute-card")
        .child(view.card_header(
            IconKind::Gauge,
            super::search::entry("provider-compute").label,
            Vec::new(),
        ))
        .child(view.rows(rows))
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
