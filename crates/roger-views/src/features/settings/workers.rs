use super::widgets::{column, fill, row, tone_fg, tone_soft_bg, BtnSize, Field, View};
use super::{run, Section};
use roger_core::{
    Border, CardsAction, Edges, FontKind, FontWeight, IconKind, NativeAction, Role, Secrecy,
    SettingsAction, TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, label, paragraph, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{
    LoadStage, NodeRoutingMode, OriginSync, PatchWorkerReq, SyncState, TerminalTarget,
    WorkerCapabilities, WorkerCommand, WorkerHubBuildInfo, WorkerMismatchKind, WorkerNodeStatus,
    WorkerNodeView, WorkerPairReq, WorkerTelemetry, WorkerUpdateState,
};
use roger_state::features::settings::{
    field, status_label, HubBusy, HubStatus, HubStatusTone, HUB_ACTION_CONNECT,
    HUB_ACTION_DISCONNECT, HUB_ACTION_TEST,
};

const INSTALL_SNIPPET: &str = "curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh\nroger-backend worker init --name \"Mac Mini\"";
const MANUAL_UPDATE_COMMAND: &str =
    "curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh";

fn short_hash(raw: &str, max_chars: usize) -> String {
    raw.trim().chars().take(max_chars).collect()
}

fn format_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('v') {
        Some(trimmed.to_string())
    } else {
        Some(format!("v{trimmed}"))
    }
}

fn format_platform(os: Option<&str>, arch: Option<&str>) -> Option<String> {
    let os = os.map(str::trim).filter(|s| !s.is_empty());
    let arch = arch.map(str::trim).filter(|s| !s.is_empty());
    match (os, arch) {
        (Some(os), Some(arch)) => Some(format!("{os}/{arch}")),
        (Some(os), None) => Some(os.to_string()),
        (None, Some(arch)) => Some(arch.to_string()),
        (None, None) => None,
    }
}

fn worker_has_build_info(cap: &WorkerCapabilities) -> bool {
    cap.worker_version
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || cap.commit.as_deref().is_some_and(|s| !s.trim().is_empty())
        || cap
            .build_profile
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || cap
            .build_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || cap.protocol_version.is_some()
}

fn format_worker_descriptor(
    cap: &WorkerCapabilities,
    include_platform: bool,
    show_unknown_build: bool,
) -> String {
    let mut parts = Vec::new();
    if let Some(ver) = cap.worker_version.as_deref().and_then(format_version) {
        parts.push(ver);
    }
    if let Some(commit) = cap.commit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(short_hash(commit, 7));
    }
    if let Some(profile) = cap
        .build_profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(profile.to_string());
    }
    match cap
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(build_id) => parts.push(format!("build {}", short_hash(build_id, 8))),
        None if show_unknown_build => parts.push("build unknown".to_string()),
        None => {}
    }
    if let Some(proto) = cap.protocol_version {
        parts.push(format!("proto v{proto}"));
    }
    if include_platform {
        if let Some(plat) = format_platform(cap.os.as_deref(), cap.arch.as_deref()) {
            parts.push(plat);
        }
    }
    if parts.is_empty() {
        "version unknown · build unknown".to_string()
    } else {
        parts.join(" · ")
    }
}

fn format_hub_descriptor(hub: &WorkerHubBuildInfo) -> String {
    let mut parts = Vec::new();
    if let Some(ver) = format_version(&hub.version) {
        parts.push(ver);
    }
    if let Some(commit) = hub.commit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(short_hash(commit, 7));
    }
    if let Some(profile) = hub
        .build_profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(profile.to_string());
    }
    match hub
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(build_id) => parts.push(format!("build {}", short_hash(build_id, 8))),
        None => parts.push("build unknown".to_string()),
    }
    if hub.protocol_version > 0 {
        parts.push(format!("proto v{}", hub.protocol_version));
    }
    if let Some(plat) = format_platform(Some(&hub.os), Some(&hub.arch)) {
        parts.push(plat);
    }
    if parts.is_empty() {
        "build unknown".to_string()
    } else {
        parts.join(" · ")
    }
}

fn pct(value: f32) -> String {
    if value.is_finite() {
        format!("{}%", value.round().clamp(0.0, 100.0))
    } else {
        "—".to_string()
    }
}

fn format_gb(value: f32) -> String {
    if value >= 10.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn format_gpu_mem(used_mb: u64, total_mb: Option<u64>) -> String {
    let fmt = |mb: u64| {
        if mb >= 1024 {
            format!("{} GB", format_gb(mb as f32 / 1024.0))
        } else {
            format!("{mb} MB")
        }
    };
    match total_mb.filter(|total| *total > 0) {
        Some(total) if used_mb >= 1024 && total >= 1024 => {
            format!(
                "{}/{} GB",
                format_gb(used_mb as f32 / 1024.0),
                format_gb(total as f32 / 1024.0)
            )
        }
        Some(total) => format!("{} / {}", fmt(used_mb), fmt(total)),
        None => fmt(used_mb),
    }
}

fn ram(telemetry: &WorkerTelemetry) -> String {
    let used_pct = pct(telemetry.ram_pct);
    let has_used = telemetry.ram_used_gb.is_finite() && telemetry.ram_used_gb > 0.0;
    let has_total = telemetry.ram_total_gb.is_finite() && telemetry.ram_total_gb > 0.0;
    match (has_used, has_total) {
        (true, true) => format!(
            "{used_pct} ({}/{} GB)",
            format_gb(telemetry.ram_used_gb),
            format_gb(telemetry.ram_total_gb)
        ),
        (true, false) => format!("{used_pct} ({} GB)", format_gb(telemetry.ram_used_gb)),
        (false, true) => format!("{used_pct} ({} GB)", format_gb(telemetry.ram_total_gb)),
        (false, false) => used_pct,
    }
}

fn format_hardware_summary(cap: &WorkerCapabilities) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(gpu) = cap
        .gpu_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let gpu_label = match cap.gpu_vram_mb.filter(|&mb| mb > 0) {
            Some(mb) if mb >= 1024 => format!("{gpu} ({}GB)", (mb + 512) / 1024),
            Some(mb) => format!("{gpu} ({mb}MB)"),
            None => gpu.to_string(),
        };
        parts.push(gpu_label);
    }
    if let Some(cpu) = cap
        .cpu_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(cpu.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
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
    let evaluating = view.state.is_loading(WorkerCommand::EvaluateRouting {});
    let suggest_btn = if evaluating {
        view.disabled_button_sized(
            "workers-suggest-routing",
            "Evaluating…",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else if view.state.workers.is_empty() {
        view.disabled_button_sized(
            "workers-suggest-routing",
            "Suggest defaults",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "workers-suggest-routing",
            "Suggest defaults",
            ButtonVariant::Secondary,
            None,
            run(WorkerCommand::EvaluateRouting {}),
        )
    };
    let instructions = column(6.0)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(view.setting_custom(
            "Routing instructions",
            "Tell Roger which tasks belong on which machine (e.g. GPU or OS rules). Used by the dispatcher alongside live worker status.",
            suggest_btn,
            true,
        ))
        .child(
            row(0.0)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(view.field(
                    Field::new(
                        field::NODE_ROUTING_INSTRUCTIONS,
                        "Routing instructions",
                        "e.g. Whenever my Linux/Omarchy machine is online, route GPU rendering and 3D asset work there because it has the fastest GPU.",
                    )
                    .rows(4),
                )),
        );
    heading(view, "workers-routing", IconKind::Layers, Vec::new())
        .child(view.setting_custom(
            "Auto routing mode",
            description,
            view.segmented_xs("workers-routing-mode", "Node routing", options.into(), &active),
            true,
        ))
        .child(divider(view.tokens))
        .child(instructions)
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

    let open_terminal_btn = if demo {
        view.disabled_button_sized(
            "workers-hub-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            "workers-hub-open-terminal",
            "Open terminal",
            ButtonVariant::Secondary,
            Some(IconKind::Terminal),
            CardsAction::OpenTerminalForTarget(TerminalTarget::Local),
        )
    };

    let mut card = heading(view, "workers-hub", IconKind::Server, vec![open_terminal_btn])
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
        .child(status_row);
    if !demo && hub.connected {
        if let Some(ver) = hub.version.as_deref().and_then(format_version) {
            let text = match hub
                .commit
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(commit) => format!("Hub {ver} · {}", short_hash(commit, 7)),
                None => format!("Hub {ver}"),
            };
            card = card.child(
                row(6.0)
                    .with_test_id("hub-build-info")
                    .with_label(text.clone())
                    .child(view.mono(&text)),
            );
        }
    }
    card.child(actions)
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

fn compare_line(view: &View<'_>, who: &str, descriptor: &str) -> Element {
    row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(who, 11.0, FontWeight::SemiBold, view.tokens.text_muted)
                .with_style(LayoutStyle::default().w(44.0).shrink(0.0)),
        )
        .child(fill(0.0).child(view.mono_primary(descriptor)))
}

fn is_offline(worker: &WorkerNodeView) -> bool {
    matches!(
        worker.status,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
    )
}

fn build_comparison(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    let tokens = view.tokens;
    let id = &worker.id;
    let needs_compare = !is_offline(worker)
        && (worker.mismatch.is_some()
            || worker.update_available
            || worker.update_status.state != WorkerUpdateState::Idle);
    if needs_compare {
        let tone = if worker.mismatch == Some(WorkerMismatchKind::ProtocolMismatch)
            || worker.update_status.state == WorkerUpdateState::Failed
        {
            Tone::Danger
        } else {
            Tone::Warning
        };
        let worker_desc = format_worker_descriptor(&worker.capabilities, true, true);
        let hub_desc = worker.hub_build.as_ref().map(format_hub_descriptor);
        let accessible_label = match &hub_desc {
            Some(hub) => format!("Worker: {worker_desc} | Hub: {hub}"),
            None => format!("Worker: {worker_desc}"),
        };
        let mut box_el = Element::column(Role::Region)
            .with_test_id(format!("worker-build-compare-{id}"))
            .with_label(accessible_label)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(4.0)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(tone, tokens))
            .with_border(Border::new(1.0, tone_fg(tone, tokens).with_alpha(0.35)))
            .with_radius(tokens.radius_sm)
            .child(compare_line(view, "Worker", &worker_desc));
        if let Some(hub_desc) = hub_desc {
            box_el = box_el.child(compare_line(view, "Hub", &hub_desc));
        }
        return Some(box_el);
    }

    if worker_has_build_info(&worker.capabilities) {
        let summary = format_worker_descriptor(&worker.capabilities, false, false);
        return Some(
            row(6.0)
                .with_test_id(format!("worker-build-compare-{id}"))
                .with_label(summary.clone())
                .child(view.mono(&summary)),
        );
    }

    None
}

fn update_error_banner(view: &View<'_>, worker: &WorkerNodeView, allow_retry: bool) -> Element {
    let tokens = view.tokens;
    let id = &worker.id;
    let status = &worker.update_status;
    let error_msg = status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Auto-update failed.");
    let attempts_text = match status.attempts {
        0 => String::new(),
        1 => "1 attempt".to_string(),
        n => format!("{n} attempts"),
    };
    let retry_note = match status
        .next_retry_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(next) => format!("Automatic retry scheduled ({next})."),
        None => "Automatic retries paused — retry manually.".to_string(),
    };
    let meta = if attempts_text.is_empty() {
        retry_note
    } else {
        format!("{attempts_text} · {retry_note}")
    };
    let full_label = format!("Auto-update failed: {error_msg} {meta}");
    let mut banner = Element::row(Role::Alert)
        .with_test_id(format!("worker-update-error-{id}"))
        .with_label(full_label)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(8.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_background(tone_soft_bg(Tone::Danger, tokens))
        .with_border(Border::new(1.0, tokens.danger.with_alpha(0.35)))
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::CircleAlert, tokens.danger, 14.0))
        .child(
            fill(2.0)
                .child(paragraph(error_msg, 12.0, tokens.text_primary, 1.45))
                .child(paragraph(&meta, 11.5, tokens.text_secondary, 1.4)),
        );
    if allow_retry {
        banner = banner.child(busy_button(
            view,
            &format!("worker-retry-inline-{id}"),
            "Retry",
            IconKind::Refresh,
            WorkerCommand::Upgrade { id: id.clone() },
            true,
        ));
    }
    banner
}

fn update_state_banner(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    let target_suffix = worker
        .update_status
        .target_build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|b| format!(" (target build {})", short_hash(b, 8)))
        .unwrap_or_default();
    let (tone, text) = match worker.update_status.state {
        WorkerUpdateState::Idle if !is_offline(worker) => match worker.mismatch {
            Some(WorkerMismatchKind::WorkerNewer) => (
                Tone::Warning,
                "Worker is running a newer Roger build than this hub. Auto-update is paused to avoid downgrading; click Match Hub Build to replace it.".to_string(),
            ),
            Some(WorkerMismatchKind::DifferentProfile) => (
                Tone::Warning,
                "Worker is running a different build profile at the same commit. Auto-update is paused; click Match Hub Build to replace it.".to_string(),
            ),
            Some(WorkerMismatchKind::DifferentBuild) => (
                Tone::Warning,
                "Worker is running a different Roger build with ambiguous provenance. Auto-update is paused; click Match Hub Build to replace it.".to_string(),
            ),
            _ => return None,
        },
        WorkerUpdateState::WaitingForIdle => (
            Tone::Warning,
            format!(
                "Auto-update queued{target_suffix} — waiting for active threads on this worker to finish."
            ),
        ),
        WorkerUpdateState::Uploading => (
            Tone::Accent,
            format!("Uploading this hub's Roger build{target_suffix} to the worker…"),
        ),
        WorkerUpdateState::Building => (
            Tone::Accent,
            format!("Worker is pulling origin/main and rebuilding Roger{target_suffix}…"),
        ),
        WorkerUpdateState::Restarting => (
            Tone::Accent,
            format!("Worker is restarting onto the new Roger build{target_suffix}…"),
        ),
        _ => return None,
    };
    Some(
        view.banner_simple(tone, &text, None)
            .with_test_id(format!("worker-update-state-{}", worker.id)),
    )
}

fn manual_update_guidance(view: &View<'_>, worker: &WorkerNodeView) -> Option<Element> {
    if is_offline(worker) {
        return None;
    }
    let needs_manual = worker.update_status.state == WorkerUpdateState::Unsupported
        || worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch)
        || worker.capabilities.can_self_update == Some(false);
    if !needs_manual {
        return None;
    }
    let tokens = view.tokens;
    let id = &worker.id;
    let raw_error = worker
        .update_status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let lower_err = raw_error.map(str::to_ascii_lowercase).unwrap_or_default();

    let (headline, reason) = if worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch) {
        let worker_plat = format_platform(
            worker.capabilities.os.as_deref(),
            worker.capabilities.arch.as_deref(),
        )
        .unwrap_or_else(|| "a different platform".to_string());
        let hub_plat = worker
            .hub_build
            .as_ref()
            .and_then(|h| format_platform(Some(&h.os), Some(&h.arch)))
            .unwrap_or_else(|| "this hub's platform".to_string());
        (
            "Manual update required (platform mismatch)",
            format!(
                "This worker runs {worker_plat} while the hub runs {hub_plat}, so the hub cannot push its own binary."
            ),
        )
    } else if lower_err.contains("404") || lower_err.contains("not found") {
        (
            "Manual update required (older worker · HTTP 404)",
            "This worker is running an older Roger build without the remote self-update endpoint (HTTP 404). Update it manually once to enable automatic updates.".to_string(),
        )
    } else if lower_err.contains("501")
        || lower_err.contains("not implemented")
        || lower_err.contains("disabled")
        || worker.capabilities.can_self_update == Some(false)
    {
        (
            "Manual update required (self-update disabled · HTTP 501)",
            "Remote self-update is disabled or unsupported on this worker. Install the matching Roger version on the worker machine and restart it.".to_string(),
        )
    } else {
        (
            "Manual update required",
            raw_error
                .unwrap_or("Automatic updates are not supported on this worker. Update roger-backend on the worker machine and restart it.")
                .to_string(),
        )
    };

    let copy_btn = view.card_button_xs(
        &format!("worker-copy-update-{id}"),
        "Copy update command",
        ButtonVariant::Secondary,
        Some(IconKind::Copy),
        UiAction::Native(NativeAction::CopyText(MANUAL_UPDATE_COMMAND.to_string())),
    );

    let header_row = row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(fill(0.0).child(label(headline, 12.0, FontWeight::SemiBold, tokens.warning)))
        .child(copy_btn);

    let mut body = fill(4.0)
        .child(header_row)
        .child(paragraph(&reason, 12.0, tokens.text_primary, 1.45));
    if let Some(err) = raw_error {
        if !reason.contains(err) && !headline.to_ascii_lowercase().contains(&err.to_ascii_lowercase()) {
            body = body.child(paragraph(err, 11.5, tokens.text_secondary, 1.4));
        }
    }
    body = body
        .child(paragraph(
            "Run on the worker machine, then restart roger-backend:",
            11.5,
            tokens.text_secondary,
            1.4,
        ))
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .child(view.mono_primary(MANUAL_UPDATE_COMMAND)),
        );

    let label_summary = format!("{headline}: {reason}");
    Some(
        Element::row(Role::Status)
            .with_test_id(format!("worker-manual-update-{id}"))
            .with_label(label_summary)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(8.0)
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(Tone::Warning, tokens))
            .with_border(Border::new(1.0, tokens.warning.with_alpha(0.35)))
            .with_radius(tokens.radius_sm)
            .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 14.0))
            .child(body),
    )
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
    if let Some(load) = worker.telemetry.load.as_ref() {
        let stage_badge = match load.stage {
            LoadStage::Open => Some((Tone::Success, "Open")),
            LoadStage::Holding => Some((Tone::Warning, "Holding")),
            LoadStage::Pausing => Some((Tone::Danger, "Pausing")),
            LoadStage::Unknown => None,
        };
        if let Some((stage_tone, stage_text)) = stage_badge {
            badges.push(
                view.status_badge(stage_tone, stage_text)
                    .with_test_id(format!("worker-load-stage-{id}")),
            );
        }
    }
    if !is_offline(worker) {
        match worker.mismatch {
            Some(WorkerMismatchKind::ProtocolMismatch) => {
                badges.push(view.status_badge(Tone::Danger, "Protocol mismatch"));
            }
            Some(WorkerMismatchKind::PlatformMismatch) => {
                badges.push(view.status_badge(Tone::Warning, "Platform mismatch"));
            }
            Some(WorkerMismatchKind::MissingBuildId) => {
                badges.push(view.status_badge(Tone::Warning, "Unverified build"));
            }
            Some(WorkerMismatchKind::WorkerNewer) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Newer Roger"));
                }
            }
            Some(WorkerMismatchKind::DifferentProfile) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Different profile"));
                }
            }
            Some(WorkerMismatchKind::DifferentBuild) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Different build"));
                }
            }
            Some(WorkerMismatchKind::BuildMismatch) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Build mismatch"));
                }
            }
            Some(WorkerMismatchKind::Unknown) => {
                if worker.update_status.state == WorkerUpdateState::Idle {
                    badges.push(view.status_badge(Tone::Warning, "Version mismatch"));
                }
            }
            None if worker.update_available
                && worker.update_status.state == WorkerUpdateState::Idle =>
            {
                badges.push(view.status_badge(Tone::Warning, "Build mismatch"));
            }
            None => {}
        }
    }
    match worker.update_status.state {
        WorkerUpdateState::Idle => {}
        WorkerUpdateState::WaitingForIdle => {
            badges.push(view.status_badge(Tone::Warning, "Waiting for idle"));
        }
        WorkerUpdateState::Uploading => {
            badges.push(view.status_badge(Tone::Accent, "Updating…"));
        }
        WorkerUpdateState::Building => {
            badges.push(view.status_badge(Tone::Accent, "Building…"));
        }
        WorkerUpdateState::Restarting => {
            badges.push(view.status_badge(Tone::Accent, "Restarting…"));
        }
        WorkerUpdateState::Failed => {
            badges.push(view.status_badge(Tone::Danger, "Auto-update failed"));
        }
        WorkerUpdateState::Unsupported => {
            badges.push(view.status_badge(Tone::Warning, "Manual update required"));
        }
        WorkerUpdateState::Unknown => {
            badges.push(view.status_badge(Tone::Warning, "Update status unknown"));
        }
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
    let is_manual_only = worker.update_status.state == WorkerUpdateState::Unsupported
        || worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch)
        || worker.capabilities.can_self_update == Some(false);
    let needs_update = worker.update_available || worker.mismatch.is_some();
    let mut actions = row(6.0);
    match worker.update_status.state {
        WorkerUpdateState::Uploading => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Updating…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Building => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Building…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Restarting => {
            actions = actions.child(view.disabled_button_sized(
                &format!("worker-upgrade-{id}"),
                "Restarting…",
                ButtonVariant::Secondary,
                BtnSize::Sm,
                true,
            ));
        }
        WorkerUpdateState::Failed if !is_manual_only => {
            actions = actions.child(busy_button(
                view,
                &format!("worker-upgrade-{id}"),
                "Retry update",
                IconKind::Refresh,
                WorkerCommand::Upgrade { id: id.clone() },
                true,
            ));
        }
        _ if needs_update && !is_manual_only => {
            let label = if worker
                .mismatch
                .is_some_and(WorkerMismatchKind::is_protected_manual_build)
            {
                "Match Hub Build"
            } else {
                "Update Roger"
            };
            actions = actions.child(busy_button(
                view,
                &format!("worker-upgrade-{id}"),
                label,
                IconKind::Refresh,
                WorkerCommand::Upgrade { id: id.clone() },
                true,
            ));
        }
        _ => {}
    }
    let open_terminal_btn = if is_offline(worker) {
        view.disabled_button_sized(
            &format!("worker-open-terminal-{id}"),
            "Open terminal",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
        .with_tooltip("Worker is offline")
    } else if !worker.capabilities.supports_terminal {
        view.disabled_button_sized(
            &format!("worker-open-terminal-{id}"),
            "Open terminal",
            ButtonVariant::Secondary,
            BtnSize::Sm,
            true,
        )
        .with_tooltip("Update this worker to open a terminal")
    } else {
        view.card_button(
            &format!("worker-open-terminal-{id}"),
            "Open terminal",
            ButtonVariant::Secondary,
            Some(IconKind::Terminal),
            CardsAction::OpenTerminalForTarget(TerminalTarget::Worker {
                node_id: id.clone(),
            }),
        )
    };
    actions = actions
        .child(open_terminal_btn)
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
    if !is_offline(worker) && !worker.capabilities.supports_terminal {
        card = card.child(
            paragraph(
                "Update this worker to open a terminal",
                11.5,
                tokens.text_muted,
                1.35,
            )
            .with_test_id(format!("worker-terminal-unsupported-{id}")),
        );
    }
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
        card = card.child(
            view.error(&format!("{} can't push to origin", worker.name))
                .with_test_id(format!("worker-origin-error-{id}")),
        );
    }
    if worker.update_status.state != WorkerUpdateState::Restarting {
        if let Some(error) = worker.last_error.as_deref().filter(|e| !e.is_empty()) {
            card = card.child(
                view.error(error)
                    .with_test_id(format!("worker-last-error-{id}")),
            );
        }
    }
    if let Some(compare) = build_comparison(view, worker) {
        card = card.child(compare);
    }
    if worker.update_status.state == WorkerUpdateState::Failed {
        card = card.child(update_error_banner(view, worker, !is_manual_only));
    } else if let Some(state_banner) = update_state_banner(view, worker) {
        card = card.child(state_banner);
    }
    if let Some(guidance) = manual_update_guidance(view, worker) {
        card = card.child(guidance);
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
    card = card.child(address);
    if let Some(hardware) = format_hardware_summary(&worker.capabilities) {
        card = card.child(
            row(6.0)
                .with_test_id(format!("worker-hardware-{id}"))
                .with_label(hardware.clone())
                .child(Element::icon(IconKind::Cpu, tokens.text_muted, 12.0))
                .child(label(
                    hardware,
                    11.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        );
    }

    if let Some(load) = worker.telemetry.load.as_ref() {
        if matches!(load.stage, LoadStage::Holding | LoadStage::Pausing) {
            if let Some(reason) =
                load.reason.as_deref().map(str::trim).filter(|r| !r.is_empty())
            {
                let load_tone = if load.stage == LoadStage::Pausing {
                    Tone::Danger
                } else {
                    Tone::Warning
                };
                card = card.child(
                    view.banner_simple(load_tone, reason, None)
                        .with_test_id(format!("worker-load-reason-{id}")),
                );
            }
        }
    }
    let telemetry = &worker.telemetry;
    let running_value = match worker.max_slots_override {
        Some(limit) => format!("{}/{limit}", telemetry.active_slots),
        None => format!("{} · Auto", telemetry.active_slots),
    };
    let mut metrics = row(6.0)
        .child(
            metric(view, "Running", running_value)
                .with_test_id(format!("worker-metric-running-{id}")),
        )
        .child(metric(view, "CPU", pct(telemetry.cpu_pct)));
    match (telemetry.gpu_pct, telemetry.gpu_mem_used_mb) {
        (Some(gpu), Some(used_mb)) => {
            let mem = format_gpu_mem(used_mb, telemetry.gpu_mem_total_mb);
            metrics = metrics.child(
                metric(view, "GPU", format!("{} ({mem})", pct(gpu)))
                    .with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (Some(gpu), None) => {
            metrics = metrics.child(
                metric(view, "GPU", pct(gpu)).with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (None, Some(used_mb)) => {
            let mem = format_gpu_mem(used_mb, telemetry.gpu_mem_total_mb);
            metrics = metrics.child(
                metric(view, "GPU", mem).with_test_id(format!("worker-metric-gpu-{id}")),
            );
        }
        (None, None) => {}
    }
    metrics = metrics.child(
        metric(view, "RAM", ram(telemetry)).with_test_id(format!("worker-metric-ram-{id}")),
    );
    card = card.child(metrics);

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

    let slots_field = field::worker_max_slots(&id);
    let slots_value = match view.state.typed_text(&slots_field) {
        Some(text) => text.to_string(),
        None => worker
            .max_slots_override
            .map(|n| n.to_string())
            .unwrap_or_default(),
    };
    let thread_limit_input = view.field(
        Field::new(&slots_field, "Thread limit", "Auto")
            .value(slots_value)
            .secrecy(Secrecy::Open)
            .align_right()
            .submit(SettingsAction::SaveTypedFields),
    );
    let thread_limit_row = view.setting_custom(
        "Thread limit",
        "Optional cap on concurrent threads for this worker (1–32). Leave blank for automatic load-based scheduling.",
        row(0.0)
            .with_style(LayoutStyle::row().w(84.0).shrink(0.0))
            .child(thread_limit_input),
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
        .child(thread_limit_row)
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
    fn worker_card_renders_thread_limit_load_stage_and_memory_metrics() {
        use roger_protocol::{LoadCaps, LoadStage, WorkerLoad};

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
                    cpu_pct: 88.0,
                    gpu_pct: Some(72.0),
                    gpu_mem_used_mb: Some(4096),
                    gpu_mem_total_mb: Some(16384),
                    ram_pct: 65.0,
                    ram_used_gb: 20.8,
                    ram_total_gb: 32.0,
                    load: Some(WorkerLoad {
                        stage: LoadStage::Holding,
                        reason: Some("CPU at 88% (cap 85%)".to_string()),
                        since: None,
                        caps: LoadCaps {
                            cpu_pct: 85,
                            gpu_pct: 85,
                            ram_pct: 85,
                        },
                    }),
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
                    active_slots: 2,
                    max_slots: 8,
                    cpu_pct: 32.0,
                    gpu_pct: None,
                    ram_pct: 40.0,
                    ram_used_gb: 25.6,
                    ram_total_gb: 64.0,
                    load: Some(WorkerLoad {
                        stage: LoadStage::Open,
                        reason: None,
                        since: None,
                        caps: LoadCaps {
                            cpu_pct: 90,
                            gpu_pct: 85,
                            ram_pct: 85,
                        },
                    }),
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
            Size::new(1280.0, 1200.0),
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
            .expect("mini thread limit field");
        assert_eq!(mini.label, "Thread limit");
        assert_eq!(mini.value.as_deref(), Some("6"));

        let studio = frame
            .ui_tree
            .find_by_test_id("settings-field-worker-max-slots-studio")
            .expect("studio thread limit field");
        assert_eq!(studio.label, "Thread limit");
        assert_eq!(studio.value.as_deref(), Some(""));

        let mini_running = frame
            .ui_tree
            .find_by_test_id("worker-metric-running-mini")
            .expect("mini running metric");
        assert_eq!(mini_running.label, "Running");
        assert_eq!(mini_running.value.as_deref(), Some("1/6"));

        let studio_running = frame
            .ui_tree
            .find_by_test_id("worker-metric-running-studio")
            .expect("studio running metric");
        assert_eq!(studio_running.label, "Running");
        assert_eq!(studio_running.value.as_deref(), Some("2 · Auto"));

        let mini_stage = frame
            .ui_tree
            .find_by_test_id("worker-load-stage-mini")
            .expect("mini load stage");
        assert_eq!(mini_stage.label, "Holding");
        let mini_reason = frame
            .ui_tree
            .find_by_test_id("worker-load-reason-mini")
            .expect("mini load reason");
        assert!(mini_reason.label.contains("CPU at 88% (cap 85%)"));

        let studio_stage = frame
            .ui_tree
            .find_by_test_id("worker-load-stage-studio")
            .expect("studio load stage");
        assert_eq!(studio_stage.label, "Open");
        assert!(frame.ui_tree.find_by_test_id("worker-load-reason-studio").is_none());

        let mini_gpu = frame
            .ui_tree
            .find_by_test_id("worker-metric-gpu-mini")
            .expect("mini gpu metric");
        assert_eq!(mini_gpu.value.as_deref(), Some("72% (4.0/16 GB)"));
        assert!(frame.ui_tree.find_by_test_id("worker-metric-gpu-studio").is_none());

        let mini_ram = frame
            .ui_tree
            .find_by_test_id("worker-metric-ram-mini")
            .expect("mini ram metric");
        assert_eq!(mini_ram.value.as_deref(), Some("65% (21/32 GB)"));
    }

    #[test]
    fn worker_mismatch_comparison_errors_and_manual_guidance_render_in_dark_and_light() {
        use roger_core::Role;
        use roger_protocol::{
            WorkerCapabilities, WorkerHubBuildInfo, WorkerMismatchKind, WorkerUpdateState,
            WorkerUpdateStatus,
        };

        let hub_build = WorkerHubBuildInfo {
            version: "0.2.0".into(),
            commit: Some("fedcba987654".into()),
            build_id: Some("9988776655443322".into()),
            protocol_version: 2,
            os: "macos".into(),
            arch: "aarch64".into(),
            ..Default::default()
        };

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.workers = vec![
            WorkerNodeView {
                id: "healthy".into(),
                name: "Healthy Mini".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                config_in_sync: true,
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.2.0".into()),
                    commit: Some("fedcba987654".into()),
                    build_id: Some("9988776655443322".into()),
                    protocol_version: Some(2),
                    os: Some("macos".into()),
                    arch: Some("aarch64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                ..Default::default()
            },
            WorkerNodeView {
                id: "failed".into(),
                name: "Failed Mini".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    commit: Some("1234567890ab".into()),
                    build_id: Some("1a2b3c4d5e6f7788".into()),
                    protocol_version: Some(2),
                    os: Some("macos".into()),
                    arch: Some("aarch64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Failed,
                    error: Some("HTTP 500 binary verification failed".into()),
                    attempts: 3,
                    next_retry_at: None,
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "waiting".into(),
                name: "Busy Studio".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    build_id: None,
                    protocol_version: Some(2),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::WaitingForIdle,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "uploading".into(),
                name: "Uploading Air".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Uploading,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "restarting".into(),
                name: "Restarting Pro".into(),
                enabled: true,
                status: WorkerNodeStatus::Offline,
                last_error: Some("Worker disconnected".into()),
                update_available: true,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Restarting,
                    target_build_id: Some("9988776655443322".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "old404".into(),
                name: "Legacy 404".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::MissingBuildId),
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Unsupported,
                    error: Some("HTTP 404 Not Found".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "no501".into(),
                name: "Disabled 501".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::ProtocolMismatch),
                capabilities: WorkerCapabilities {
                    can_self_update: Some(false),
                    protocol_version: Some(1),
                    ..Default::default()
                },
                hub_build: Some(hub_build.clone()),
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Unsupported,
                    error: Some("HTTP 501 self-update disabled".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            WorkerNodeView {
                id: "linux".into(),
                name: "Linux Box".into(),
                enabled: true,
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::PlatformMismatch),
                capabilities: WorkerCapabilities {
                    worker_version: Some("0.1.0".into()),
                    os: Some("linux".into()),
                    arch: Some("x86_64".into()),
                    ..Default::default()
                },
                hub_build: Some(hub_build),
                ..Default::default()
            },
        ];

        let bundle = TokenBundle::embedded();
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 2400.0);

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

            let healthy_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-healthy")
                .expect("healthy summary");
            assert!(healthy_cmp.label.contains("v0.2.0"));
            assert!(healthy_cmp.label.contains("build 99887766"));
            assert!(healthy_cmp.label.contains("proto v2"));

            let failed_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-failed")
                .expect("failed compare");
            assert!(failed_cmp
                .label
                .contains("v0.1.0 · 1234567 · build 1a2b3c4d · proto v2 · macos/aarch64"));
            assert!(failed_cmp
                .label
                .contains("v0.2.0 · fedcba9 · build 99887766 · proto v2 · macos/aarch64"));

            let err = frame
                .ui_tree
                .find_by_test_id("worker-update-error-failed")
                .expect("failed error banner");
            assert_eq!(err.role, Role::Alert);
            assert!(err.label.contains("HTTP 500 binary verification failed"));
            assert!(err.label.contains("3 attempts"));
            assert!(err.label.contains("paused"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-retry-inline-failed")
                .is_some());
            let retry_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-failed")
                .expect("retry button");
            assert_eq!(retry_btn.label, "Retry update");

            let waiting_cmp = frame
                .ui_tree
                .find_by_test_id("worker-build-compare-waiting")
                .expect("waiting compare");
            assert!(waiting_cmp.label.contains("build unknown"));
            let waiting_banner = frame
                .ui_tree
                .find_by_test_id("worker-update-state-waiting")
                .expect("waiting banner");
            assert!(waiting_banner.label.contains("waiting for active threads"));

            let uploading_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-uploading")
                .expect("uploading btn");
            assert_eq!(uploading_btn.label, "Updating…");
            assert!(uploading_btn.disabled);
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-update-state-uploading")
                .is_some());

            let restarting_btn = frame
                .ui_tree
                .find_by_test_id("worker-upgrade-restarting")
                .expect("restarting btn");
            assert_eq!(restarting_btn.label, "Restarting…");
            assert!(restarting_btn.disabled);
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-update-state-restarting")
                .is_some());
            assert!(
                !frame
                    .ui_tree
                    .nodes
                    .iter()
                    .any(|n| n.role == Role::Alert && n.label.contains("Worker disconnected")),
                "restarting worker must not show a disconnect alert banner"
            );

            let old404 = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-old404")
                .expect("404 guidance");
            assert!(old404.label.contains("HTTP 404"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-copy-update-old404")
                .is_some());
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-upgrade-old404")
                .is_none());

            let no501 = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-no501")
                .expect("501 guidance");
            assert!(no501.label.contains("501"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-copy-update-no501")
                .is_some());

            let linux = frame
                .ui_tree
                .find_by_test_id("worker-manual-update-linux")
                .expect("platform mismatch guidance");
            assert!(linux.label.contains("linux/x86_64"));
            assert!(linux.label.contains("macos/aarch64"));
            assert!(frame
                .ui_tree
                .find_by_test_id("worker-upgrade-linux")
                .is_none());

            let tab_badge = frame
                .ui_tree
                .find_by_test_id("settings-nav-workers-badge")
                .expect("workers tab badge");
            assert_eq!(tab_badge.label, "7");

            let main_banner = frame
                .ui_tree
                .find_by_test_id("version-mismatch-banner")
                .expect("main window mismatch banner");
            assert_eq!(main_banner.role, Role::Alert);
        }
    }

    #[test]
    fn routing_instructions_field_suggest_button_and_hardware_summary_render() {
        use roger_protocol::WorkerCapabilities;
        use roger_state::features::settings::field;

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.settings_open = true;
        state.settings_section = SettingsSection::Workers;
        state.settings = Some(AppSettings {
            node_routing_instructions: "Send GPU rendering to Omarchy.".to_string(),
            ..Default::default()
        });

        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let viewport = Size::new(1280.0, 1200.0);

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
        let field_node = frame
            .ui_tree
            .find_by_test_id(field::NODE_ROUTING_INSTRUCTIONS)
            .expect("routing instructions field");
        assert_eq!(
            field_node.value.as_deref(),
            Some("Send GPU rendering to Omarchy.")
        );
        let suggest_disabled = frame
            .ui_tree
            .find_by_test_id("workers-suggest-routing")
            .expect("suggest defaults button");
        assert!(suggest_disabled.disabled);
        assert_eq!(suggest_disabled.label, "Suggest defaults");

        state.workers = vec![WorkerNodeView {
            id: "omarchy".to_string(),
            name: "Omarchy Box".to_string(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                gpu_model: Some("RTX 4090".to_string()),
                gpu_vram_mb: Some(24576),
                cpu_model: Some("AMD Ryzen 9 7950X".to_string()),
                ..Default::default()
            },
            ..Default::default()
        }];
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
        let suggest_enabled = frame
            .ui_tree
            .find_by_test_id("workers-suggest-routing")
            .expect("suggest defaults button");
        assert!(!suggest_enabled.disabled);
        let hardware = frame
            .ui_tree
            .find_by_test_id("worker-hardware-omarchy")
            .expect("worker hardware summary");
        assert_eq!(hardware.label, "RTX 4090 (24GB) · AMD Ryzen 9 7950X");
    }
}
