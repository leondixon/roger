use super::widgets::{column, fill, row, Field, View};
use super::{run, Section};
use roger_core::{FontWeight, IconKind, NativeAction, Secrecy, SettingsAction, UiAction};
use roger_kit::{ButtonVariant, Tone};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{
    PatchWorkerReq, WorkerCommand, WorkerNodeStatus, WorkerNodeView, WorkerPairReq, WorkerTelemetry,
};
use roger_state::features::settings::{field, status_label};

const INSTALL_SNIPPET: &str = "gh repo clone leondixon/roger-rust && cd roger-rust\ncargo build --release -p roger-backend\nmkdir -p ~/.local/bin && cp target/release/roger-backend ~/.local/bin/\n~/.local/bin/roger-backend worker init --name \"Mac Mini\"";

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
    view.card(id).child(
        row(7.0)
            .child(Element::icon(icon, view.tokens.text_secondary, 14.0))
            .child(
                fill(2.0)
                    .child(view.title(entry.label))
                    .child(view.detail(entry.description)),
            )
            .children(actions),
    )
}

fn pair(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let mut card = heading(view, "workers-pair", IconKind::Plus, Vec::new());
    if let Some(error) = &draft.pair_error {
        card = card.child(view.error(error));
    }
    let input = |id, name, placeholder, secrecy| {
        view.form_row(
            name,
            view.field(
                Field::new(id, name, placeholder)
                    .secrecy(secrecy)
                    .submit(SettingsAction::PairWorker),
            ),
        )
    };
    let auto_sync = !draft.pair_without_sync;
    let pairing = view.state.is_loading(WorkerCommand::Pair {
        body: WorkerPairReq::default(),
    });
    card.child(input(field::WORKER_NAME, "Name", "Mac Mini", Secrecy::Open))
        .child(input(
            field::WORKER_URL,
            "Tailscale URL",
            "http://100.x.y.z:47822",
            Secrecy::Open,
        ))
        .child(input(
            field::WORKER_TOKEN,
            "Pairing token",
            "Paste token from worker init",
            Secrecy::Masked,
        ))
        .child(view.checkbox(
            "worker-pair-autosync",
            "Auto-sync MCP servers & configs after pairing",
            auto_sync,
            SettingsAction::SetPairAutoSync(!auto_sync),
        ))
        .child(row(0.0).child(fill(0.0)).child(view.submit_button(
            "worker-pair",
            "Pair worker",
            "Pairing…",
            pairing,
            SettingsAction::PairWorker,
        )))
}

fn install(view: &View<'_>) -> Element {
    let copy = view
        .button(
            "workers-copy-install",
            "Copy commands",
            ButtonVariant::Secondary,
            None,
            UiAction::Native(NativeAction::CopyText(INSTALL_SNIPPET.to_string())),
        )
        .with_label("Copy macOS worker install commands");
    heading(view, "workers-install", IconKind::Terminal, vec![copy])
        .child(view.mono(INSTALL_SNIPPET))
}

fn busy_button(
    view: &View<'_>,
    id: &str,
    text: &str,
    icon: IconKind,
    command: WorkerCommand,
) -> Element {
    if view.state.is_loading(command.clone()) {
        view.disabled_button(id, text, ButtonVariant::Secondary)
    } else {
        view.button(id, text, ButtonVariant::Secondary, Some(icon), run(command))
    }
}

fn metric(view: &View<'_>, name: &str, value: String) -> Element {
    row(4.0)
        .with_label(name)
        .with_value(value.clone())
        .with_style(LayoutStyle::row().gap(4.0).px(7.0).py(2.0).shrink(0.0))
        .with_background(view.tokens.bg_elevated)
        .with_radius(view.tokens.radius_sm)
        .child(view.muted(name))
        .child(view.text(&value, 11.5, FontWeight::Medium, view.tokens.text_primary))
}

fn worker(view: &View<'_>, worker: &WorkerNodeView) -> Element {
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
    let mut title = row(7.0)
        .child(Element::icon(IconKind::Cpu, view.tokens.text_secondary, 14.0))
        .child(view.title(&worker.name))
        .child(view.badge(status_label(worker.status), tone))
        .child(view.badge(sync_label, sync_tone));
    if worker.update_available {
        title = title.child(view.badge("Older Roger", Tone::Warning));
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
        )
    } else {
        busy_button(
            view,
            &format!("worker-drain-{id}"),
            "Drain",
            IconKind::Stop,
            WorkerCommand::Drain { id: id.clone() },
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
        ))
        .child(busy_button(
            view,
            &format!("worker-test-{id}"),
            "Test",
            IconKind::Activity,
            WorkerCommand::Test { id: id.clone() },
        ))
        .child(toggle)
        .child(fill(0.0));
    let key = format!("worker:{id}");
    if !view.confirming(&key) {
        actions = actions.child(view.icon_button(
            &format!("worker-delete-{id}"),
            &format!("Remove worker {}", worker.name),
            IconKind::X,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }

    let mut card = view
        .card(&format!("worker-{id}"))
        .with_label(worker.name.clone())
        .child(title)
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
    if let Some(error) = worker.last_error.as_deref().filter(|e| !e.is_empty()) {
        card = card.child(view.error(error));
    }
    let mut address = row(10.0).child(view.mono(&worker.tailscale_url));
    if let Some(hostname) = worker.capabilities.hostname.as_deref() {
        address = address.child(view.muted(hostname));
    }

    let telemetry = &worker.telemetry;
    let mut metrics = row(6.0)
        .child(metric(
            view,
            "Slots",
            format!("{}/{}", telemetry.active_slots, telemetry.max_slots),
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
            view.badge(text, tone)
                .with_label(title.clone())
                .with_tooltip(title)
        });
        card = card.child(
            row(6.0)
                .with_label(format!("Installed agents on {}", worker.name))
                .children(pills),
        );
    }

    let auto_sync = "Keep up to date";
    let update = WorkerCommand::Update {
        id: id.clone(),
        body: PatchWorkerReq {
            auto_sync_configs: Some(!worker.auto_sync_configs),
            ..Default::default()
        },
    };
    let switch = format!("worker-autosync-{id}");
    card.child(
        row(16.0)
            .child(fill(2.0).child(view.title(auto_sync)).child(view.detail(
                "Send this Mac's Roger build, MCP servers and agent config automatically. A new build waits until no thread is running there.",
            )))
            .child(view.switch(&switch, auto_sync, worker.auto_sync_configs, run(update))),
    )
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
    ));

    let mut blocks = Vec::new();
    if view.show("workers-pair") {
        blocks.push(pair(view));
    }
    if view.show("workers-install") {
        blocks.push(install(view));
    }
    if view.show("workers-list") {
        let entry = super::search::entry("workers-list");
        let mut block = column(8.0)
            .with_test_id("workers-list")
            .with_label(entry.label)
            .child(view.title(entry.label))
            .child(view.detail(entry.description));
        if let Some(error) = state.load_error(WorkerCommand::List {}) {
            block = block.child(view.error(error));
        }
        if state.workers.is_empty() {
            block = block.child(view.empty(
                "workers-empty",
                "No worker nodes paired yet",
                Some(
                    "Install roger-backend on another Mac over Tailscale, run worker init, and pair it above to offload threads.",
                ),
            ));
        } else {
            block = block.children(state.workers.iter().map(|w| worker(view, w)));
        }
        blocks.push(block);
    }
    Section { actions, blocks }
}
