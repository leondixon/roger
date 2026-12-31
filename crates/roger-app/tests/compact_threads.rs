#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    InputEvent, Modifiers, Point, PointerButton, Rect, ResolvedTokens, Size, TextMeasurer, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const NOW_MS: i64 = 1_800_000_000_000;
const RECENT: &str = "2027-01-15T07:50:00Z";
const PHONES: [(f32, f32); 2] = [(320.0, 568.0), (390.0, 844.0)];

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

fn live(threads: usize) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.now_ms = NOW_MS;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = (1..=threads)
        .map(|n| OrchTask {
            id: format!("t{n}"),
            title: format!("Retry failed uploads {n}"),
            goal: "Retry failed uploads".into(),
            status: OrchTaskStatus::Running,
            project_id: Some("p1".into()),
            model: "claude-sonnet".into(),
            created_at: RECENT.into(),
            updated_at: RECENT.into(),
            ..Default::default()
        })
        .collect();
    state
}

fn harness(state: AppState, width: f32, height: f32) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(width, height));
    app.render_frame().unwrap();
    app.take_effects();
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        app.shot_png(format!("{folder}/{name}-{}.png", app.viewport().width))
            .unwrap();
    }
}

fn bounds(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> Rect {
    let frame = app.render_frame().unwrap();
    frame
        .ui_tree
        .find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no node {test_id}"))
        .bounds
}

fn present(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> bool {
    let frame = app.render_frame().unwrap();
    frame.ui_tree.find_by_test_id(test_id).is_some()
}

fn refreshes(effects: &[BackendEffect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, BackendEffect::RefreshBootstrap))
        .count()
}

fn resets(effects: &[BackendEffect]) -> usize {
    let reset = ApiCommand::from(ChatCommand::ResetOrchestrator {});
    effects
        .iter()
        .filter(|effect| matches!(effect, BackendEffect::Api(command) if **command == reset))
        .count()
}

fn pan(
    app: &mut TestHarness<impl ViewRenderer>,
    from: Point,
    finger_down: f32,
    cancelled: bool,
) -> Vec<BackendEffect> {
    app.send(InputEvent::PointerMove(from)).unwrap();
    app.send(InputEvent::PanStart(from)).unwrap();
    app.send(InputEvent::Scroll {
        delta_x: 0.0,
        delta_y: -finger_down,
        precise: true,
        modifiers: Modifiers::default(),
    })
    .unwrap();
    app.send(InputEvent::PanEnd { cancelled }).unwrap();
    app.render_frame().unwrap();
    app.take_effects()
}

#[test]
fn the_thread_list_reaches_the_tab_bar() {
    for (width, height) in PHONES {
        for count in [1, 30] {
            let mut app = harness(live(count), width, height);
            let tabs = bounds(&mut app, "compact-tab-bar");
            let list = bounds(&mut app, "threads-list");
            let gap = tabs.y - list.bottom();
            assert!((0.0..=9.0).contains(&gap), "{width}: gap {gap}");
            assert!(!present(&mut app, "slack-pill"));
        }
    }
}

#[test]
fn the_first_thread_stays_put_while_the_summary_and_status_load() {
    for (width, height) in PHONES {
        let mut app = harness(live(3), width, height);
        let row = bounds(&mut app, "task-row-t1");
        assert_eq!(bounds(&mut app, "dock-summary").height, 32.0);
        shot(&mut app, "threads-unloaded");

        let state = app.state_mut();
        let available = IntegrationCheck {
            available: true,
            ..Default::default()
        };
        state.features.settings.integrations = Some(IntegrationsStatusResponse {
            claude_code: available.clone(),
            antigravity: available,
        });
        state.features.settings.claude_usage = Some(AntigravityUsageResponse {
            available: true,
            fetched_at: RECENT.into(),
            groups: vec![AntigravityQuotaGroup {
                name: "Claude".into(),
                buckets: vec![AntigravityQuotaBucket {
                    id: "5h".into(),
                    name: "5h limit".into(),
                    window: "5h".into(),
                    remaining_pct: 62.0,
                    remaining_fraction: 0.62,
                    used_pct: 38.0,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(bounds(&mut app, "task-row-t1"), row, "usage moved the list");

        app.state_mut().settings = Some(AppSettings {
            slack_bot_token: "xoxb".into(),
            ..Default::default()
        });
        assert!(app.state().slack_configured());
        assert_eq!(bounds(&mut app, "task-row-t1"), row, "Slack moved the list");

        app.state_mut().compute = Some(ComputeSnapshot {
            ram_pct: 58.0,
            active_tasks: 3,
            max_concurrent_tasks: 4,
            ..Default::default()
        });
        assert_eq!(bounds(&mut app, "task-row-t1"), row, "load moved the list");

        app.state_mut().features.composer.echo =
            Some("Started a thread to retry the uploads that failed overnight".into());
        assert_eq!(bounds(&mut app, "task-row-t1"), row, "echo moved the list");
        let echo = bounds(&mut app, "launcher-echo");
        let refresh = bounds(&mut app, "dock-refresh-btn");
        assert!(echo.right() <= refresh.x, "{echo:?} {refresh:?}");
        assert!(refresh.width >= 44.0 && refresh.height >= 44.0);
        assert!(!present(&mut app, "dock-reset-btn"));
        assert!(!present(&mut app, "dock-collapse-btn"));
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "dock-summary-usage", "label_contains": "62% left" },
                { "op": "assert_node", "test_id": "dock-compute-strip", "label_contains": "3/4 slots" }
            ]),
        );
        shot(&mut app, "threads-loaded");

        for (trigger, popover) in [
            ("dock-summary-usage", "dock-usage-claude"),
            ("dock-compute-strip", "dock-compute"),
        ] {
            run(
                &mut app,
                json!([
                    { "op": "click", "test_id": trigger },
                    { "op": "wait", "seconds": 1 }
                ]),
            );
            let panel = bounds(&mut app, popover);
            assert!(
                panel.x >= 0.0
                    && panel.right() <= width
                    && panel.y >= 0.0
                    && panel.bottom() <= height,
                "{popover} {panel:?} leaves {width}x{height}"
            );
            shot(&mut app, popover);
            run(&mut app, json!([{ "op": "press_key", "key": "Escape" }]));
        }
    }
}

#[test]
fn pulling_the_top_of_the_list_refreshes_once() {
    for (width, height) in PHONES {
        for count in [1, 30] {
            let mut app = harness(live(count), width, height);
            let list = bounds(&mut app, "threads-list");
            let low = Point::new(list.center().x, list.bottom() - 40.0);
            let effects = pan(&mut app, low, 90.0, false);
            assert_eq!(refreshes(&effects), 1, "{width} with {count}: {effects:?}");
            assert_eq!(resets(&effects), 0);
            run(
                &mut app,
                json!([{ "op": "assert_node", "test_id": "dock-refresh-btn", "label_contains": "Refreshing" }]),
            );
        }
    }
}

#[test]
fn the_pull_row_follows_the_finger() {
    let mut app = harness(live(3), 320.0, 568.0);
    let row = bounds(&mut app, "task-row-t1");
    let from = bounds(&mut app, "threads-list").center();
    app.send(InputEvent::PanStart(from)).unwrap();
    let drag = |app: &mut TestHarness<_>, by: f32| {
        app.send(InputEvent::Scroll {
            delta_x: 0.0,
            delta_y: -by,
            precise: true,
            modifiers: Modifiers::default(),
        })
        .unwrap();
    };
    drag(&mut app, 40.0);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "dock-pull-indicator", "label_contains": "Pull to refresh" }]),
    );
    assert_eq!(bounds(&mut app, "dock-pull-indicator").height, 40.0);
    drag(&mut app, 60.0);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "dock-pull-indicator", "label_contains": "Release to refresh" }]),
    );
    assert_eq!(bounds(&mut app, "dock-pull-indicator").height, 72.0);
    shot(&mut app, "threads-pulling");
    app.send(InputEvent::PanEnd { cancelled: false }).unwrap();
    assert!(!present(&mut app, "dock-pull-indicator"));
    assert_eq!(bounds(&mut app, "task-row-t1"), row);
}

#[test]
fn a_short_cancelled_or_scrolled_pull_refreshes_nothing() {
    for (width, height) in PHONES {
        let mut app = harness(live(30), width, height);
        let from = bounds(&mut app, "threads-list").center();
        assert_eq!(refreshes(&pan(&mut app, from, 40.0, false)), 0);
        assert_eq!(refreshes(&pan(&mut app, from, 90.0, true)), 0);

        let top = bounds(&mut app, "task-row-t1").y;
        assert_eq!(refreshes(&pan(&mut app, from, -60.0, false)), 0);
        let scrolled = bounds(&mut app, "task-row-t1").y;
        assert!(
            scrolled < top,
            "upward pan did not scroll: {top} {scrolled}"
        );

        assert_eq!(refreshes(&pan(&mut app, from, 90.0, false)), 0);
        assert!(!app.state().is_refreshing());
    }
}

#[test]
fn the_refresh_button_reloads_and_keeps_the_session() {
    for (width, height) in PHONES {
        let mut app = harness(live(3), width, height);
        let at = bounds(&mut app, "dock-refresh-btn").center();
        for event in [
            InputEvent::PointerDown {
                point: at,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            },
            InputEvent::PointerUp {
                point: at,
                button: PointerButton::Primary,
            },
        ] {
            app.send(event).unwrap();
        }
        app.render_frame().unwrap();
        let effects = app.take_effects();
        assert_eq!(refreshes(&effects), 1, "{effects:?}");
        assert_eq!(resets(&effects), 0, "{effects:?}");
        shot(&mut app, "threads-refreshing");
    }
}

#[test]
fn more_starts_a_fresh_session_and_counts_unread_slack() {
    for (width, height) in PHONES {
        let mut state = live(1);
        state.settings = Some(AppSettings {
            slack_bot_token: "xoxb".into(),
            ..Default::default()
        });
        state.slack_threads = vec![SlackThread {
            id: "s1".into(),
            unread_count: 3,
            ..Default::default()
        }];
        let mut app = harness(state, width, height);
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "compact-tab-more" },
                { "op": "assert_node", "test_id": "compact-more-slack", "label_contains": "3 new" }
            ]),
        );
        let row = bounds(&mut app, "compact-more-reset");
        let tabs = bounds(&mut app, "compact-tab-bar");
        assert!(row.bottom() <= tabs.y && row.right() <= width, "{row:?}");
        shot(&mut app, "more");
        app.take_effects();
        run(
            &mut app,
            json!([{ "op": "click", "test_id": "compact-more-reset" }]),
        );
        assert_eq!(resets(&app.take_effects()), 1);
        run(
            &mut app,
            json!([{ "op": "click", "test_id": "compact-more-reset" }]),
        );
        assert_eq!(resets(&app.take_effects()), 0);
    }
}

#[test]
fn the_desktop_dock_keeps_its_own_buttons() {
    let mut app = harness(live(3), 1280.0, 820.0);
    if !present(&mut app, "threads-list") {
        app.state_mut().threads_dock_expanded ^= true;
    }
    assert!(present(&mut app, "dock-reset-btn"));
    assert!(!present(&mut app, "dock-refresh-btn"));
    assert!(!present(&mut app, "dock-summary"));
}
