#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, NodeId, ResolvedTokens, Role, SettingsSection, Size, TextMeasurer, UiAction,
    UiTree, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};
use std::collections::HashMap;

const NOW_MS: i64 = 1_800_000_000_000;

fn renderer() -> impl ViewRenderer {
    FnViewRenderer::new(
        |state: &AppState,
         tokens: &ResolvedTokens,
         viewport: Size,
         mode: ViewMode,
         time: f32,
         ui: &Interaction,
         fonts: &dyn TextMeasurer| {
            Ok(roger_views::render_view_with(
                state, tokens, viewport, mode, time, ui, 1, fonts,
            ))
        },
    )
}

fn harness(state: AppState, size: Size) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(size);
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    let _ = std::fs::create_dir_all(&folder);
    let path = format!("{folder}/{name}.png");
    run(app, json!([{ "op": "shot", "path": path }]));
}

fn assert_descendants_fit_horizontally(tree: &UiTree, root_id: NodeId, context: &str) {
    let by_id: HashMap<NodeId, _> = tree.nodes.iter().map(|n| (n.id, n)).collect();
    let container = by_id[&root_id];
    let left = container.bounds.x;
    let right = container.bounds.x + container.bounds.width;
    let mut stack = container.children.clone();
    while let Some(id) = stack.pop() {
        let Some(node) = by_id.get(&id) else {
            continue;
        };
        if node.bounds.width > 0.0 && node.bounds.height > 0.0 {
            let n_left = node.bounds.x;
            let n_right = node.bounds.x + node.bounds.width;
            assert!(
                n_left >= left - 1.0 && n_right <= right + 1.0,
                "{context}: descendant role={:?} test_id={:?} label={:?} bounds={:?} overflows container {:?}",
                node.role,
                node.test_id,
                node.label,
                node.bounds,
                container.bounds,
            );
        }
        stack.extend(node.children.iter().copied());
    }
}

#[test]
fn performance_popover_worker_rows_stay_inside_card_and_popover() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.this_machine.hub = true;
    state.this_machine.role = roger_protocol::MachineRole::Hub;
    state.now_ms = NOW_MS;
    state.compute = Some(ComputeSnapshot {
        cpu_pct: 42.0,
        ram_pct: 61.0,
        gpu_pct: Some(28.0),
        active_tasks: 10,
        max_concurrent_tasks: 10,
        queued_tasks: 6,
        auto_paused_tasks: 2,
        caps_enabled: true,
        max_cpu_pct: 90,
        max_ram_pct: 85,
        max_gpu_pct: 85,
        ..Default::default()
    });
    state.workers = vec![
        WorkerNodeView {
            id: "omarchy".into(),
            name: "omarchy".into(),
            tailscale_url: "http://omarchy:47822".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            update_available: true,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            telemetry: WorkerTelemetry {
                cpu_pct: 47.0,
                ram_pct: 64.0,
                gpu_pct: Some(33.0),
                active_slots: 5,
                load: Some(WorkerLoad {
                    stage: LoadStage::Open,
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "long".into(),
            name: "production-linux-build-worker-us-west-2-very-long-hostname".into(),
            tailscale_url: "http://prod:47822".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            update_available: true,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            telemetry: WorkerTelemetry {
                cpu_pct: 91.0,
                ram_pct: 89.0,
                active_slots: 12,
                load: Some(WorkerLoad {
                    stage: LoadStage::Pausing,
                    reason: Some("RAM at 89% (cap 85%)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    let paused_on_omarchy = OrchTask {
        id: "t-omarchy-paused".into(),
        title: "Paused task on omarchy".into(),
        status: OrchTaskStatus::Paused,
        node_id: Some("omarchy".into()),
        ..Default::default()
    };
    state.tasks = vec![paused_on_omarchy];

    let mut app = harness(state, Size::new(1440.0, 900.0));
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-compute-strip" }]),
    );
    let frame = app.render_frame().unwrap();
    let popover = frame
        .ui_tree
        .nodes
        .iter()
        .find(|n| n.role == Role::Dialog && n.label == "Performance and compute caps")
        .expect("performance popover dialog");
    assert_descendants_fit_horizontally(&frame.ui_tree, popover.id, "performance popover");

    for card_id in ["dock-worker-omarchy", "dock-worker-long"] {
        let card = frame.ui_tree.find_by_test_id(card_id).expect(card_id);
        assert_descendants_fit_horizontally(&frame.ui_tree, card.id, card_id);
    }
    let counts = frame
        .ui_tree
        .find_by_test_id("dock-worker-counts-omarchy")
        .expect("omarchy counts");
    assert_eq!(counts.label, "5 running · 1 paused");
    shot(&mut app, "perf-popover-omarchy");
}

#[test]
fn settings_sections_stay_inside_narrow_and_compact_containers() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.this_machine.hub = true;
    state.this_machine.role = roger_protocol::MachineRole::Hub;
    state.now_ms = NOW_MS;
    state.workers = vec![WorkerNodeView {
        id: "omarchy".into(),
        name: "Studio Mac in the upstairs office with a long name".into(),
        tailscale_url: "http://studio-mac-upstairs-office.tailnet.ts.net:47822".into(),
        enabled: true,
        status: WorkerNodeStatus::Degraded,
        mismatch: Some(WorkerMismatchKind::DifferentProfile),
        capabilities: WorkerCapabilities {
            hostname: Some("studio-mac-upstairs-office.local".into()),
            supports_terminal: true,
            agents: ["claude", "antigravity", "codex", "gemini-cli"]
                .into_iter()
                .map(|id| WorkerAgentCapability {
                    id: id.into(),
                    available: true,
                    version: Some("1.0.0".into()),
                    logged_in: id != "codex",
                    problem: (id == "codex").then(|| AgentProblem {
                        kind: AgentProblemKind::FailedToRun,
                        detail: "/home/pi/.nvm/versions/node/v22.12.1/bin/codex: Exec format error"
                            .into(),
                    }),
                })
                .collect(),
            cpu_model: Some("Apple M2 Ultra 24-core".into()),
            gpu_model: Some("Apple M2 Ultra 76-core Integrated GPU".into()),
            gpu_vram_mb: Some(196_608),
            ..Default::default()
        },
        telemetry: WorkerTelemetry {
            cpu_pct: 62.0,
            ram_pct: 71.0,
            gpu_pct: Some(48.0),
            active_slots: 4,
            load: Some(WorkerLoad {
                stage: LoadStage::Holding,
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    }];
    state.apply_action(UiAction::OpenSettings(SettingsSection::Providers));

    for (label, size) in [
        ("narrow-desktop", Size::new(780.0, 800.0)),
        ("compact", Size::new(393.0, 852.0)),
    ] {
        let mut app = harness(state.clone(), size);
        for (section, card_id) in [
            (SettingsSection::Providers, "orchestration-card"),
            (SettingsSection::Workers, "worker-omarchy"),
        ] {
            app.state_mut()
                .apply_action(UiAction::OpenSettings(section));
            if section == SettingsSection::Workers {
                app.state_mut()
                    .features
                    .settings
                    .draft
                    .expanded_workers
                    .insert("omarchy".into());
            }
            let frame = app.render_frame().unwrap();
            if let Some(card) = frame.ui_tree.find_by_test_id(card_id) {
                assert_descendants_fit_horizontally(
                    &frame.ui_tree,
                    card.id,
                    &format!("{label}:{card_id}"),
                );
            }
        }
        let frame = app.render_frame().unwrap();
        assert!(
            frame
                .ui_tree
                .find_by_test_id("worker-agent-problem-omarchy-codex")
                .is_some(),
            "{label}: the reason codex is unavailable is missing"
        );
        shot(&mut app, &format!("settings-workers-{label}"));
    }
}

#[test]
fn orbit_toolbar_stays_within_narrow_and_compact_viewports() {
    for (label, size, click_orbit_tab) in [
        ("narrow-desktop", Size::new(680.0, 800.0), false),
        ("compact", Size::new(393.0, 852.0), true),
    ] {
        let mut state = AppState::demo();
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
        let mut app = harness(state, size);
        if click_orbit_tab {
            run(&mut app, json!([{ "op": "click", "test_id": "compact-tab-orbit" }]));
        }
        let frame = app.render_frame().unwrap();
        let toolbar = frame
            .ui_tree
            .find_by_test_id("orbit-toolbar")
            .unwrap_or_else(|| panic!("{label}: orbit-toolbar missing"));
        assert!(
            toolbar.bounds.x >= -1.0 && toolbar.bounds.x + toolbar.bounds.width <= size.width + 1.0,
            "{label}: orbit-toolbar {:?} overflows viewport {size:?}",
            toolbar.bounds
        );
        assert_descendants_fit_horizontally(
            &frame.ui_tree,
            toolbar.id,
            &format!("orbit-toolbar@{label}"),
        );
        shot(&mut app, &format!("orbit-toolbar-{label}"));
    }
}

#[test]
fn demo_cards_stay_inside_narrow_and_compact_viewports() {
    for (label, size) in [
        ("narrow-desktop", Size::new(780.0, 800.0)),
        ("compact", Size::new(393.0, 852.0)),
    ] {
        let mut app = harness(AppState::demo(), size);
        let frame = app.render_frame().unwrap();
        if let Some(head) = frame.ui_tree.find_by_test_id("card-head") {
            assert!(
                head.bounds.x >= -1.0 && head.bounds.x + head.bounds.width <= size.width + 1.0,
                "{label}: card-head {:?} overflows viewport {size:?}",
                head.bounds
            );
            assert_descendants_fit_horizontally(
                &frame.ui_tree,
                head.id,
                &format!("{label}:card-head"),
            );
        }
        shot(&mut app, &format!("demo-card-{label}"));
    }
}
