use super::widgets::{column, fill, row, BtnSize, Field, View};
use super::{run, Section};
use roger_core::{
    Border, Edges, FontKind, FontWeight, IconKind, NativeAction, Role, Secrecy, SettingsAction,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, label, paragraph, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{
    NodeRoutingMode, OriginSync, PatchWorkerReq, SyncState, WorkerCommand, WorkerNodeStatus,
    WorkerNodeView, WorkerPairReq, WorkerTelemetry,
};
use roger_state::features::settings::{
    effective_worker_max_slots, field, status_label, HubBusy, HubStatus, HubStatusTone,
    HUB_ACTION_CONNECT, HUB_ACTION_DISCONNECT, HUB_ACTION_TEST,
};

const INSTALL_SNIPPET: &str = "curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh\nroger-backend worker init --name \"Mac Mini\"";

fn pct(value: f32) -> String {
    if value.is_finite() {
        format!("{}%", value.round().clamp(0.0, 100.0))
    } else {
        "—".to_string()
    }
}

fn ram(telemetry: &WorkerTelemetry) -> String {
    let total = telemetry.ram_total_gb;
    let used = pct(telemetry.ram_pct);
    if !total.is_finite() || total <= 0.0 {
        return used;
    }
    if total >= 10.0 {
        format!("{used} ({} GB)", total.round())
    } else {
        format!("{used} ({total:.1} GB)")
    }
}

fn heading(view: &View<'_>, id: &str, icon: IconKind, actions: Vec<Element>) -> Element {
    let entry = super::search::entry(id);
    view.card(id).child(view.card_header_desc(
        icon,
        entry.label,
        entry.description,
        actions,
    ))
}

fn routing(view: &View<'_>) -> Element {
    let mode = view
        .state
        .settings
        .as_ref()
        .map(|s| s.node_routing_mode)
        .unwrap_or_default();
    let active = mode.as_str();
    let options = [
        ("Balanced", "balanced"),
        ("Prefer workers", "prefer_workers"),
        ("Local first", "local_first"),
    ]
    .map(|(label, value)| {
        let patch = serde_json::json!({ "node_routing_mode": value });
        (label, value, SettingsAction::Patch(patch).into())
    });
    let description = match mode {
        NodeRoutingMode::Balanced => {
            "Spreads new Auto threads evenly across this Mac and online workers by slot usage and live CPU/RAM/GPU load, keeping light headroom on this Mac."
        }
        NodeRoutingMode::PreferWorkers => {
            "Routes eligible Auto threads to idle paired workers first, using this Mac once workers are busy or offline."
        }
        NodeRoutingMode::LocalFirst => {
            "Runs Auto threads on this Mac first and overflows to paired workers only when local caps or load are reached."
        }
    };
    heading(view, "workers-routing", IconKind::Layers, Vec::new()).child(
        view.setting_custom(
            "Auto routing mode",
            description,
            view.segmented_xs("workers-routing-mode", "Node routing", options.into(), &active),
            true,
        ),
    )
}

fn hub(view: &View<'_>) -> Element {
    let state = view.state;
    let tokens = view.tokens;
    let hub = &state.features.settings.hub;
    let draft = &state.features.settings.draft;
    let demo = state.connection.is_demo();

    let shown = draft
        .revealed
        .iter()
        .any(|revealed| revealed == field::HUB_TOKEN);
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let token_placeholder = if hub.has_saved_token {
        "Saved in Keychain"
    } else {
        "Paste hub token"
    };
    let token_control = row(6.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            view.field(
                Field::new(field::HUB_TOKEN, "Hub token", token_placeholder)
                    .secrecy(secrecy)
                    .submit(UiAction::Custom(HUB_ACTION_CONNECT.to_string())),
            ),
        )
        .child(view.surface_icon_button(
            "reveal-hub-token",
            &format!("{verb} hub token"),
            if shown { IconKind::EyeOff } else { IconKind::Eye },
            SettingsAction::ToggleReveal(field::HUB_TOKEN.to_string()),
        ));

    let (status_tone, status_text) = if demo {
        (HubStatusTone::Neutral, "Not connected".to_string())
    } else {
        hub.status_line(state.now_ms)
    };
    let dot_color = match status_tone {
        HubStatusTone::Neutral => tokens.text_muted,
        HubStatusTone::Success => tokens.success,
        HubStatusTone::Warning => tokens.warning,
        HubStatusTone::Danger => tokens.danger,
    };
    let text_color = match status_tone {
        HubStatusTone::Neutral => tokens.text_secondary,
        HubStatusTone::Success => tokens.text_primary,
        HubStatusTone::Warning => tokens.warning,
        HubStatusTone::Danger => tokens.danger,
    };
    let status_row = row(8.0)
        .with_role(Role::Status)
        .with_test_id("hub-status")
        .with_label(status_text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.5),
        )
        .child(fill(0.0).child(paragraph(&status_text, 12.0, text_color, 1.4)));

    let busy = hub.busy.is_some();
    let test_btn = if demo || busy {
        view.disabled_button_sized(
            "hub-test",
            if hub.busy == Some(HubBusy::Testing) {
                "Testing…"
            } else {
                "Test connection"
            },
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "hub-test",
            "Test connection",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(HUB_ACTION_TEST.to_string()),
        )
    };

    let sync_healthy = hub.sync_status.as_ref().is_none_or(|sync| {
        matches!(
            sync.state,
            SyncState::UpToDate | SyncState::Syncing | SyncState::Connecting
        )
    });
    let connect_disabled = demo
        || busy
        || (hub.connected
            && matches!(hub.status, HubStatus::Connected { .. })
            && sync_healthy
            && !hub.sync_unsupported
            && state.field_text(field::HUB_TOKEN).trim().is_empty());
    let connect_btn = if connect_disabled {
        view.disabled_button_sized(
            "hub-connect",
            if hub.busy == Some(HubBusy::Connecting) {
                "Connecting…"
            } else {
                "Connect"
            },
            ButtonVariant::Primary,
            BtnSize::Sm,
            false,
        )
    } else {
        view.btn_sized(
            "hub-connect",
            "Connect",
            ButtonVariant::Primary,
            BtnSize::Sm,
            None,
            UiAction::Custom(HUB_ACTION_CONNECT.to_string()),
            false,
        )
    };

    let disconnect_btn = if demo || !hub.connected {
        view.disabled_button_sized(
            "hub-disconnect",
            "Disconnect",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "hub-disconnect",
            "Disconnect",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(HUB_ACTION_DISCONNECT.to_string()),
        )
    };

    let actions = row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(fill(0.0))
        .child(test_btn)
        .child(connect_btn)
        .child(disconnect_btn);

    heading(view, "workers-hub", IconKind::Server, Vec::new())
        .child(
            column(8.0)
                .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                .child(view.form_row(
                    "Address",
                    view.field(
                        Field::new(field::HUB_ADDRESS, "Hub address", "http://100.x.y.z:47821")
                            .submit(UiAction::Custom(HUB_ACTION_CONNECT.to_string())),
                    ),
                ))
                .child(view.form_row("Token", token_control)),
        )
        .child(status_row)
        .child(actions)
}

fn pair(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let mut card = heading(view, "workers-pair", IconKind::Plus, Vec::new());
    if let Some(error) = &draft.pair_error {
        card = card.child(view.error(error));
    }
    let input = |id, name, placeholder| {
        view.form_row(
            name,
            view.field(Field::new(id, name, placeholder).submit(SettingsAction::PairWorker)),
        )
    };
    let shown = draft
        .revealed
        .iter()
        .any(|revealed| revealed == field::WORKER_TOKEN);
    let secrecy = if shown {
        Secrecy::Private
    } else {
        Secrecy::Masked
    };
    let verb = if shown { "Hide" } else { "Show" };
    let token_control = row(6.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            view.field(
                Field::new(
                    field::WORKER_TOKEN,
                    "Pairing token",
                    "Paste token from worker init",
                )
                .secrecy(secrecy)
                .submit(SettingsAction::PairWorker),
            ),
        )
        .child(view.surface_icon_button(
            "reveal-worker-token",
            &format!("{verb} worker pairing token"),
            if shown { IconKind::EyeOff } else { IconKind::Eye },
            SettingsAction::ToggleReveal(field::WORKER_TOKEN.to_string()),
        ));
    let auto_sync = !draft.pair_without_sync;
    let pairing = view.state.is_loading(WorkerCommand::Pair {
        body: WorkerPairReq::default(),
    });
    card.child(
        column(8.0)
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .child(input(field::WORKER_NAME, "Name", "Mac Mini"))
            .child(input(
                field::WORKER_URL,
                "Tailscale URL",
                "http://100.x.y.z:47822",
            ))
            .child(view.form_row("Pairing token", token_control)),
    )
    .child(view.checkbox(
        "worker-pair-autosync",
        "Auto-sync MCP servers & configs after pairing",
        auto_sync,
        SettingsAction::SetPairAutoSync(!auto_sync),
    ))
    .child(row(0.0).child(fill(0.0)).child(view.submit_button_icon(
        "worker-pair",
        "Pair worker",
        "Pairing…",
        Some(IconKind::Plus),
        pairing,
        SettingsAction::PairWorker,
    )))
}

fn install(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let copy = view
        .button_xs(
            "workers-copy-install",
            "Copy commands",
            ButtonVariant::Ghost,
            Some(IconKind::Copy),
            UiAction::Native(NativeAction::CopyText(INSTALL_SNIPPET.to_string())),
        )
        .with_label("Copy macOS worker install commands");
    let code_box = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(Element::text(
            INSTALL_SNIPPET,
            TextStyle {
                font: FontKind::Mono,
                size: 12.0,
                weight: FontWeight::Regular,
                line_height: 1.55,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    heading(view, "workers-install", IconKind::Terminal, vec![copy]).child(code_box)
}

fn busy_button(
    view: &View<'_>,
    id: &str,
    text: &str,
    icon: IconKind,
    command: WorkerCommand,
    in_card: bool,
) -> Element {
    if view.state.is_loading(command.clone()) {
        view.disabled_button_sized(id, text, ButtonVariant::Secondary, BtnSize::Sm, in_card)
    } else if in_card {
        view.card_button(id, text, ButtonVariant::Secondary, Some(icon), run(command))
    } else {
        view.button(id, text, ButtonVariant::Secondary, Some(icon), run(command))
    }
}

fn metric(view: &View<'_>, name: &str, value: String) -> Element {
    let tokens = view.tokens;
    row(5.0)
        .with_label(name)
        .with_value(value.clone())
        .with_style(
            LayoutStyle::row()
                .gap(5.0)
                .padding(Edges::xy(8.0, 3.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(label(name, 11.5, FontWeight::Medium, tokens.text_muted))
        .child(label(
            value,
            11.5,
            FontWeight::SemiBold,
            tokens.text_primary,
        ))
}

fn worker(view: &View<'_>, worker: &WorkerNodeView) -> Element {
    let tokens = view.tokens;
    let id = worker.id.clone();
    let tone = match worker.status {
        WorkerNodeStatus::Online => Tone::Success,
        WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => Tone::Warning,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => Tone::Danger,
    };
    let (sync_label, sync_tone) = if worker.config_in_sync {
        ("In sync", Tone::Success)
    } else {
        ("Out of date", Tone::Warning)
    };
    let mut badges = vec![
        view.status_badge(tone, status_label(worker.status)),
        view.status_badge(sync_tone, sync_label),
    ];
    if worker.update_available {
        badges.push(view.status_badge(Tone::Warning, "Older Roger"));
    }

    let origin_syncs: Vec<&OriginSync> = view
        .state
        .project_origin_statuses
        .values()
        .flat_map(|status| status.workers.iter())
        .filter_map(|(node_id, sync)| (node_id == &worker.id).then_some(sync))
        .collect();
    let origin_auth_failed = origin_syncs
        .iter()
        .any(|sync| matches!(sync, OriginSync::AuthFailed { .. }));
    if origin_auth_failed {
        badges.push(view.status_badge(Tone::Danger, "Origin auth failed"));
    } else if let Some(OriginSync::Unreachable { error }) = origin_syncs
        .iter()
        .find(|sync| matches!(sync, OriginSync::Unreachable { .. }))
    {
        badges.push(
            view.status_badge(Tone::Warning, "Origin unreachable")
                .with_tooltip(error.clone()),
        );
    } else if let Some(OriginSync::Diverged {
        local_ahead,
        remote_ahead,
    }) = origin_syncs
        .iter()
        .find(|sync| matches!(sync, OriginSync::Diverged { .. }))
    {
        badges.push(view.status_badge(
            Tone::Warning,
            format!("Origin diverged (+{local_ahead} / -{remote_ahead})"),
        ));
    } else if !origin_syncs.is_empty() {
        badges.push(view.status_badge(Tone::Success, "Origin synced"));
    }

    let draining = worker.status == WorkerNodeStatus::Draining || !worker.enabled;
    let toggle = if draining {
        busy_button(
            view,
            &format!("worker-resume-{id}"),
            "Resume",
            IconKind::Play,
            WorkerCommand::Update {
                id: id.clone(),
                body: PatchWorkerReq {
                    enabled: Some(true),
                    ..Default::default()
                },
            },
            true,
        )
    } else {
        busy_button(
            view,
            &format!("worker-drain-{id}"),
            "Drain",
            IconKind::Pause,
            WorkerCommand::Drain { id: id.clone() },
            true,
        )
    };
    let mut actions = row(6.0);
    if worker.update_available {
        actions = actions.child(busy_button(
            view,
            &format!("worker-upgrade-{id}"),
            "Update Roger",
            IconKind::Refresh,
            WorkerCommand::Upgrade { id: id.clone() },
            true,
        ));
    }
    actions = actions
        .child(busy_button(
            view,
            &format!("worker-sync-{id}"),
            "Sync MCP & Configs",
            IconKind::Refresh,
            WorkerCommand::SyncConfig {
                id: id.clone(),
                include_mcp_secrets: true,
            },
            true,
        ))
        .child(busy_button(
            view,
            &format!("worker-test-{id}"),
            "Test",
            IconKind::Activity,
            WorkerCommand::Test { id: id.clone() },
            true,
        ))
        .child(toggle)
        .child(fill(0.0));
    let key = format!("worker:{id}");
    if !view.confirming(&key) {
        actions = actions.child(view.danger_icon_button(
            &format!("worker-delete-{id}"),
            &format!("Remove worker {}", worker.name),
            IconKind::Trash2,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }

    let header = view.card_header_titled(
        IconKind::Server,
        label(&worker.name, 13.5, FontWeight::SemiBold, tokens.text_strong),
        badges,
        Vec::new(),
    );
    let mut card = view
        .card(&format!("worker-{id}"))
        .with_label(worker.name.clone())
        .child(header)
        .child(actions);
    if view.confirming(&key) {
        card = card.child(view.confirm_bar(
            &format!("worker-confirm-{id}"),
            &format!(
                "Removes “{}” from Roger. Active remote tasks will need to be re-run if interrupted.",
                worker.name
            ),
            "Remove",
            SettingsAction::DeleteWorker(id.clone()),
        ));
    }
    if origin_auth_failed {
        card = card.child(view.error(&format!("{} can't push to origin", worker.name)));
    }
    if let Some(error) = worker.last_error.as_deref().filter(|e| !e.is_empty()) {
        card = card.child(view.error(error));
    }
    let mut address = row(8.0).child(view.mono(&worker.tailscale_url));
    if let Some(hostname) = worker.capabilities.hostname.as_deref() {
        address = address.child(label(
            hostname,
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }

    let telemetry = &worker.telemetry;
    let effective_slots = effective_worker_max_slots(worker);
    let mut metrics = row(6.0)
        .child(metric(
            view,
            "Slots",
            format!("{}/{}", telemetry.active_slots, effective_slots),
        ))
        .child(metric(view, "CPU", pct(telemetry.cpu_pct)));
    if let Some(gpu) = telemetry.gpu_pct {
        metrics = metrics.child(metric(view, "GPU", pct(gpu)));
    }
    metrics = metrics.child(metric(view, "RAM", ram(telemetry)));
    card = card.child(address).child(metrics);

    if !worker.capabilities.agents.is_empty() {
        let pills = worker.capabilities.agents.iter().map(|agent| {
            let (tone, text, title) = match (agent.available, agent.logged_in) {
                (true, true) => {
                    let version = agent.version.as_deref().map(|v| format!(" ({v})"));
                    let ready = format!("{} ready{}", agent.id, version.unwrap_or_default());
                    (Tone::Success, agent.id.clone(), ready)
                }
                (true, false) => (
                    Tone::Warning,
                    format!("{} · sign in", agent.id),
                    format!("{} installed, sign-in required", agent.id),
                ),
                (false, _) => (
                    Tone::Muted,
                    agent.id.clone(),
                    format!("{} unavailable", agent.id),
                ),
            };
            view.status_badge(tone, text)
                .with_label(title.clone())
                .with_tooltip(title)
        });
        card = card.child(
            row(6.0)
                .with_label(format!("Installed agents on {}", worker.name))
                .children(pills),
        );
    }

    let default_slots = if worker.telemetry.max_slots > 0 {
        worker.telemetry.max_slots
    } else {
        worker.capabilities.max_concurrent_tasks.max(1)
    };
    let default_slots_text = default_slots.to_string();
    let slots_field = field::worker_max_slots(&id);
    let current_slots = effective_worker_max_slots(worker);
    let slots_value = match view.state.typed_text(&slots_field) {
        Some(text) => text.to_string(),
        None => current_slots.to_string(),
    };
    let max_threads_input = view.field(
        Field::new(&slots_field, "Max threads", &default_slots_text)
            .value(slots_value)
            .secrecy(Secrecy::Open)
            .align_right()
            .submit(SettingsAction::SaveTypedFields),
    );
    let max_threads_row = view.setting_custom(
        "Max threads",
        "Maximum concurrent threads Roger will schedule on this worker (1–32).",
        row(0.0)
            .with_style(LayoutStyle::row().w(84.0).shrink(0.0))
            .child(max_threads_input),
        true,
    );

    let auto_sync = "Keep up to date";
    let update = WorkerCommand::Update {
        id: id.clone(),
        body: PatchWorkerReq {
            auto_sync_configs: Some(!worker.auto_sync_configs),
            ..Default::default()
        },
    };
    let switch = format!("worker-autosync-{id}");
    card.child(divider(tokens))
        .child(max_threads_row)
        .child(divider(tokens))
        .child(view.setting_custom(
            auto_sync,
            "Send this Mac's Roger build, MCP servers and agent config automatically. A new build waits until no thread is running there.",
            view.switch_small(&switch, auto_sync, worker.auto_sync_configs, run(update)),
            true,
        ))
}

pub(super) fn build(view: &View<'_>) -> Section {
    let state = view.state;
    let mut actions = Vec::new();
    if state.workers.len() > 1 {
        let command = WorkerCommand::SyncAll {
            include_mcp_secrets: true,
        };
        actions.push(if state.is_loading(command.clone()) {
            view.disabled_button("workers-sync-all", "Syncing…", ButtonVariant::Secondary)
        } else {
            view.button(
                "workers-sync-all",
                "Sync All",
                ButtonVariant::Secondary,
                Some(IconKind::Refresh),
                run(command),
            )
        });
    }
    actions.push(busy_button(
        view,
        "workers-refresh",
        "Refresh",
        IconKind::Refresh,
        WorkerCommand::List {},
        false,
    ));

    let mut blocks = Vec::new();
    if view.show("workers-hub") {
        blocks.push(hub(view));
    }
    if view.show("workers-routing") {
        blocks.push(routing(view));
    }
    if view.show("workers-pair") {
        blocks.push(pair(view));
    }
    if view.show("workers-install") {
        blocks.push(install(view));
    }
    if view.show("workers-list") {
        let entry = super::search::entry("workers-list");
        let mut block = column(10.0)
            .with_test_id("workers-list")
            .with_label(entry.label)
            .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
            .child(
                column(2.0)
                    .child(view.title(entry.label))
                    .child(view.detail(entry.description)),
            );
        if let Some(error) = state.load_error(WorkerCommand::List {}) {
            block = block.child(view.error(error));
        }
        if state.workers.is_empty() {
            block = block.child(view.empty_with_icon(
                "workers-empty",
                Some(IconKind::Cloud),
                "No worker nodes paired yet",
                Some(
                    "Install roger-backend on another Mac over Tailscale, run worker init, and pair it above to offload threads.",
                ),
            ));
        } else {
            block = block.child(
                column(8.0)
                    .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                    .children(state.workers.iter().map(|w| worker(view, w))),
            );
        }
        blocks.push(block);
    }
    Section { actions, blocks }
}

#[cfg(test)]
mod tests {
    use crate::render_view;
    use roger_core::{AccentName, SettingsSection, Size, ThemeMode, ViewMode};
    use roger_protocol::{
        AppSettings, HubInfo, NodeRoutingMode, SyncState, SyncStatus, WorkerNodeStatus,
        WorkerNodeView, WorkerTelemetry,
    };
    use roger_state::{AppState, ConnectionStatus, HubEvent, HubProbeOutcome};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn hub_section_renders_sync_description_and_status_in_dark_and_light() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.now_ms = 1_798_365_900_000;
        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://100.64.1.2:47820".into(),
            outcome: HubProbeOutcome::Connected(HubInfo {
                hub: true,
                name: "mini".into(),
                machine_id: "m-1".into(),
                version: "0.1.0".into(),
                commit: None,
            }),
            saved_token: true,
            at_ms: state.now_ms,
        });
        state.apply_hub_event(HubEvent::SyncStatusUpdated {
            status: SyncStatus {
                on: true,
                hub_name: Some("mini".into()),
                state: SyncState::UpToDate,
                waiting: 0,
                clashes: 0,
                ..SyncStatus::default()
            },
        });

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            let status = frame
                .ui_tree
                .find_by_test_id("hub-status")
                .expect("hub-status node");
            assert_eq!(status.label, "In step with mini");
            let has_description = frame.ui_tree.nodes.iter().any(|n| {
                n.label
                    .contains("Keeps this Mac's threads in step with a Roger that is always on.")
            });
            assert!(has_description, "missing updated Hub description in {theme:?}");
            let has_old_text = frame
                .ui_tree
                .nodes
                .iter()
                .any(|n| n.label.contains("Syncing is not available yet"));
            assert!(!has_old_text, "old placeholder text still rendered");
        }

        state.apply_hub_event(HubEvent::SyncUnsupported);
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let frame = render_view(
            &state,
            &tokens,
            viewport,
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );
        let status = frame
            .ui_tree
            .find_by_test_id("hub-status")
            .expect("hub-status node");
        assert_eq!(status.label, "Update Roger to sync.");
    }

    #[test]
    fn routing_mode_control_renders_and_updates_in_dark_and_light() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 820.0);

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = bundle.resolve(theme, AccentName::Indigo, 3);
            state.settings = None;
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            assert!(
                frame.ui_tree.find_by_test_id("workers-routing-mode").is_some(),
                "missing workers-routing-mode in {theme:?}"
            );
            let balanced = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-balanced")
                .expect("balanced option");
            assert!(balanced.selected, "Balanced should be active by default in {theme:?}");

            state.settings = Some(AppSettings {
                node_routing_mode: NodeRoutingMode::PreferWorkers,
                ..Default::default()
            });
            let frame = render_view(
                &state,
                &tokens,
                viewport,
                ViewMode::Main,
                0.0,
                None,
                None,
                0,
                &engine,
            );
            let prefer = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-prefer-workers")
                .expect("prefer workers option");
            assert!(prefer.selected, "Prefer workers should be selected in {theme:?}");
            let balanced = frame
                .ui_tree
                .find_by_test_id("workers-routing-mode-balanced")
                .expect("balanced option");
            assert!(!balanced.selected, "Balanced should not be selected in {theme:?}");
        }
    }

    #[test]
    fn worker_card_renders_max_threads_input() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.workers = vec![
            WorkerNodeView {
                id: "mini".to_string(),
                name: "Mac Mini".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                max_slots_override: Some(6),
                telemetry: WorkerTelemetry {
                    active_slots: 1,
                    max_slots: 4,
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "studio".to_string(),
                name: "Mac Studio".to_string(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                max_slots_override: None,
                telemetry: WorkerTelemetry {
                    active_slots: 0,
                    max_slots: 8,
                    ..Default::default()
                },
                ..Default::default()
            },
        ];

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let frame = render_view(
            &state,
            &tokens,
            Size::new(1280.0, 960.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &engine,
        );

        let mini = frame
            .ui_tree
            .find_by_test_id("settings-field-worker-max-slots-mini")
            .expect("mini max slots field");
        assert_eq!(mini.value.as_deref(), Some("6"));

        let studio = frame
            .ui_tree
            .find_by_test_id("settings-field-worker-max-slots-studio")
            .expect("studio max slots field");
        assert_eq!(studio.value.as_deref(), Some("8"));
    }
}
