use super::widgets::{column, fill, row, BtnSize, Field, View};
use super::{run, Section};
use roger_core::{IconKind, Secrecy, SettingsAction, UiAction};
use roger_kit::{ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{SettingsCommand, SlackStatus, SlackTokenKind};
use roger_state::features::settings::field;

fn credential(view: &View<'_>, entry: &str, id: &str, placeholder: &str) -> Element {
    let info = super::search::entry(entry);
    let shown = view.state.features.settings.draft.revealed.iter();
    let shown = shown.into_iter().any(|revealed| revealed == id);
    // why: a revealed secret is readable on screen but still stays out of the accessibility tree.
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let control = row(6.0)
        .with_style(LayoutStyle::row().gap(6.0).w(276.0).align(Align::Center).shrink(0.0))
        .child(
            view.field(
                Field::new(id, info.label, placeholder)
                    .secrecy(secrecy)
                    .submit(SettingsAction::SaveCredentials),
            ),
        )
        .child(view.surface_icon_button(
            &format!("reveal-{entry}"),
            &format!("{verb} {}", info.label),
            if shown { IconKind::EyeOff } else { IconKind::Eye },
            SettingsAction::ToggleReveal(id.to_string()),
        ));
    view.setting_custom(info.label, info.description, control, true)
}

fn credentials(view: &View<'_>) -> Element {
    let state = view.state;
    let mut card = view
        .card("credentials-card")
        .child(view.card_header(IconKind::KeyRound, "API credentials", Vec::new()))
        .child(view.card_detail_code(&[
            (
                "Stored locally in Roger settings and never exposed to agent subprocesses. Environment variables ",
                false,
            ),
            ("LINEAR_API_KEY", true),
            (" and ", false),
            ("SLACK_USER_TOKEN", true),
            (" also work as fallbacks.", false),
        ]));
    let mut rows = Vec::new();
    if view.show("linear-key") {
        rows.push(credential(
            view,
            "linear-key",
            field::LINEAR_KEY,
            "lin_api_…",
        ));
    }
    if view.show("slack-token") {
        let mut slack_row = credential(view, "slack-token", field::SLACK_TOKEN, "xoxp-…");
        let bot_only = state.settings.as_ref().is_some_and(|s| {
            s.slack_user_token.is_empty() && !s.slack_bot_token.is_empty()
        });
        if bot_only {
            slack_row = column(6.0)
                .child(slack_row)
                .child(view.card_detail(
                    "Your saved bot token keeps working until you add your own user token.",
                ));
        }
        rows.push(slack_row);
    }
    if !rows.is_empty() {
        card = card.child(view.rows(rows));
    }
    let dirty = [field::LINEAR_KEY, field::SLACK_TOKEN]
        .into_iter()
        .any(|id| state.settings_field_changed(id));
    let save = if state.saving_credentials() {
        view.disabled_button_sized("credentials-save", "Saving…", ButtonVariant::Primary, BtnSize::Md, false)
    } else if dirty {
        view.button_md(
            "credentials-save",
            "Save credentials",
            ButtonVariant::Primary,
            None,
            SettingsAction::SaveCredentials,
        )
    } else {
        view.disabled_button_sized(
            "credentials-save",
            "Save credentials",
            ButtonVariant::Primary,
            BtnSize::Md,
            false,
        )
    };
    card.child(row(0.0).child(fill(0.0)).child(save))
}

fn slack_label(status: &SlackStatus) -> Option<String> {
    let account = status.account.as_ref()?;
    if status.token_kind == Some(SlackTokenKind::Bot) {
        return Some(format!("Connected as {} (bot)", account.user));
    }
    let mut label = format!("Connected as {}", account.user);
    if !account.team.is_empty() {
        label = format!("{label} · {}", account.team);
    }
    Some(label)
}

fn service(
    view: &View<'_>,
    id: &str,
    name: &str,
    description: &str,
    (tone, label): (Tone, &str),
    action: Option<Element>,
    extra: Option<Element>,
) -> Element {
    let badge = view
        .status_badge(tone, label)
        .with_test_id(format!("integration-{id}-status"))
        .with_label(label);
    let line = row(16.0)
        .with_test_id(format!("integration-{id}"))
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .py(10.0)
                .gap(16.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            fill(2.0)
                .child(
                    row(6.0)
                        .child(Element::icon(IconKind::Plug, view.tokens.text_strong, 12.0))
                        .child(view.title(name)),
                )
                .child(view.detail(description)),
        )
        .child(row(8.0).child(badge).children(action));
    match extra {
        Some(extra) => column(6.0).child(line).child(extra),
        None => line,
    }
}

fn connect(view: &View<'_>, id: &str, text: &str, target: &str) -> Element {
    view.button(
        id,
        text,
        ButtonVariant::Secondary,
        None,
        SettingsAction::FocusSetting(target.to_string()),
    )
}

fn statuses(view: &View<'_>) -> Element {
    let entry = super::search::entry("integration-status");
    let mut block = column(10.0)
        .with_test_id("integration-status")
        .with_label(entry.label)
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
        .child(
            column(2.0)
                .child(view.title(entry.label))
                .child(view.detail(entry.description)),
        );
    let command = SettingsCommand::ExternalStatus {};
    if let Some(error) = view.state.load_error(command.clone()) {
        block = block.child(view.error(error));
    }
    let default_status = roger_protocol::ExternalIntegrationsStatus::default();
    let loading = view.state.features.settings.external.is_none() && view.state.is_loading(command);
    let status = view
        .state
        .features
        .settings
        .external
        .as_ref()
        .unwrap_or(&default_status);

    let linear = status.linear.configured;
    let linear_row = service(
        view,
        "linear",
        "Linear",
        "Issue search, detail lookup, comments, and updates.",
        if loading {
            (Tone::Neutral, "Checking…")
        } else if linear {
            (Tone::Success, "Configured")
        } else {
            (Tone::Neutral, "Not configured")
        },
        (!linear && !loading).then(|| connect(view, "linear-connect", "Connect", field::LINEAR_KEY)),
        None,
    );

    let slack = &status.slack;
    let error = slack.error.as_deref().filter(|e| !e.is_empty());
    let account = slack_label(slack);
    let badge = if loading {
        (Tone::Neutral, "Checking…")
    } else if error.is_some() {
        (Tone::Danger, "Not connected")
    } else if let Some(account) = &account {
        (Tone::Success, account.as_str())
    } else if slack.configured {
        (Tone::Success, "Configured")
    } else {
        (Tone::Neutral, "Not configured")
    };
    let text = if error.is_some() {
        "Update token"
    } else {
        "Connect"
    };
    let slack_row = service(
        view,
        "slack",
        "Slack",
        "Channels and DMs, history and threads, and posting.",
        badge,
        (!loading && (error.is_some() || !slack.configured))
            .then(|| connect(view, "slack-connect", text, field::SLACK_TOKEN)),
        error.map(|e| view.status(e, view.tokens.danger)),
    );

    let browser = &status.browser;
    let install = (!loading && !browser.playwright_available).then(|| {
        let command = SettingsCommand::InstallBrowser {};
        if browser.installing || view.state.is_loading(command.clone()) {
            view.disabled_button("playwright-install", "Installing…", ButtonVariant::Secondary)
        } else {
            view.button(
                "playwright-install",
                "Install Playwright",
                ButtonVariant::Secondary,
                None,
                run(command),
            )
        }
    });
    let browser_row = service(
        view,
        "browser",
        "Browser (Playwright)",
        "Headless page capture and screenshot gallery.",
        if loading {
            (Tone::Neutral, "Checking…")
        } else if browser.playwright_available {
            (Tone::Success, "Playwright ready")
        } else {
            (Tone::Neutral, "Fallback mode")
        },
        install,
        None,
    );
    block = block.child(view.rows(vec![linear_row, slack_row, browser_row]));
    let failures = [
        view.state.load_error(SettingsCommand::InstallBrowser {}),
        browser.last_error.as_deref(),
    ];
    if let Some(error) = failures.into_iter().flatten().find(|e| !e.is_empty()) {
        block = block.child(view.error(error));
    }
    block
}

pub(super) fn build(view: &View<'_>) -> Section {
    let command = SettingsCommand::ExternalStatus {};
    let refresh = if view.state.is_loading(command) {
        view.disabled_button("integrations-refresh", "Refreshing…", ButtonVariant::Secondary)
    } else {
        view.button(
            "integrations-refresh",
            "Refresh",
            ButtonVariant::Secondary,
            Some(IconKind::Refresh),
            UiAction::from(SettingsAction::RefreshIntegrations),
        )
    };
    let mut blocks = Vec::new();
    if view.show("linear-key") || view.show("slack-token") {
        blocks.push(credentials(view));
    }
    if view.show("integration-status") {
        blocks.push(statuses(view));
    }
    Section {
        actions: vec![refresh],
        blocks,
    }
}
