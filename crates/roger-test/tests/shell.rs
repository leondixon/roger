use roger_core::{
    ComposerAction, FrameOutput, InputEvent, PointerButton, ResolvedTokens, ShellAction, Size,
    TextMeasurer, ThemeMode, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::{Attachment, OrchEvent, OrchTask, OrchTaskStatus, ServerEvent};
use roger_state::features::shell::KeyContext;
use roger_state::logic::threads::thread_context::ReplyCard;
use roger_state::AppState;
use roger_test::{FnViewRenderer, TestHarness};
use roger_tokens::TokenStore;

type Render = fn(
    &AppState,
    &ResolvedTokens,
    Size,
    ViewMode,
    f32,
    &Interaction,
    &dyn TextMeasurer,
) -> anyhow::Result<FrameOutput>;
type Harness = TestHarness<FnViewRenderer<Render>>;

fn render(
    state: &AppState,
    tokens: &ResolvedTokens,
    viewport: Size,
    mode: ViewMode,
    time: f32,
    ui: &Interaction,
    measurer: &dyn TextMeasurer,
) -> anyhow::Result<FrameOutput> {
    Ok(roger_views::render_view_with(
        state, tokens, viewport, mode, time, ui, 1, measurer,
    ))
}

fn harness(state: AppState) -> Harness {
    let renderer = FnViewRenderer(render as Render);
    let mut harness =
        TestHarness::new(state, TokenStore::embedded(), renderer).expect("an offscreen renderer");
    harness.set_viewport(Size::new(1280.0, 820.0));
    harness
}

fn live() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:0", false);
    state.connection = roger_state::ConnectionStatus::Connected;
    state
}

fn dispatch(harness: &mut Harness, action: impl Into<UiAction>) {
    harness.state_mut().apply_action(action.into());
}

fn frame(harness: &mut Harness) {
    harness.render_frame().expect("a frame");
}

fn run(harness: &mut Harness, steps: &str) {
    harness
        .run_script_json(steps)
        .unwrap_or_else(|error| panic!("{error:#}"));
}

fn shoot(harness: &mut Harness, name: &str) {
    let Some(folder) = std::env::var_os("ROGER_SHOTS") else {
        return;
    };
    for (theme, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
        dispatch(harness, UiAction::SetTheme(theme));
        let path = std::path::Path::new(&folder).join(format!("{name}-{suffix}.png"));
        harness.shot_png(path).expect("a screenshot");
    }
}

fn picture(name: &str, width: u32, height: u32) -> Attachment {
    let url = format!(
        "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='{width}' \
         height='{height}'><rect width='100%25' height='100%25' fill='steelblue'/>\
         <circle cx='50%25' cy='50%25' r='20%25' fill='white'/></svg>"
    );
    Attachment {
        id: name.into(),
        original_name: name.into(),
        url,
        is_image: true,
        ..Default::default()
    }
}

#[test]
fn the_lightbox_zooms_steps_through_the_gallery_and_closes() {
    let mut harness = harness(live());
    let images = vec![
        picture("wide.svg", 2048, 1024),
        picture("small.svg", 300, 200),
    ];
    dispatch(&mut harness, ShellAction::OpenLightbox { images, index: 0 });
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"lightbox-zoom","label_contains":"Zoom 51%"},
            {"op":"click","test_id":"lightbox-actual"},
            {"op":"assert_node","test_id":"lightbox-zoom","label_contains":"Zoom 100%"},
            {"op":"click","test_id":"lightbox-reset"},
            {"op":"click","test_id":"lightbox-zoom-in"},
            {"op":"assert_node","test_id":"lightbox-zoom","label_contains":"Zoom 64%"}
        ]"#,
    );
    shoot(&mut harness, "lightbox-zoomed");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"lightbox-next"},
            {"op":"assert_node","test_id":"lightbox-zoom","label_contains":"Zoom 100%"},
            {"op":"assert_node","test_id":"lightbox-image","label_contains":"small.svg"}
        ]"#,
    );
    shoot(&mut harness, "lightbox-gallery");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"lightbox-close"},
            {"op":"wait","seconds":0.5},
            {"op":"assert_absent","test_id":"lightbox-image"}
        ]"#,
    );
    assert!(harness.state().features.shell.lightbox.is_none());
}

#[test]
fn an_image_that_cannot_load_says_so_and_escape_closes() {
    let mut harness = harness(live());
    let mut broken = picture("gone.png", 1, 1);
    broken.url = "/api/attachments/gone.png".into();
    let images = vec![broken];
    dispatch(&mut harness, ShellAction::OpenLightbox { images, index: 0 });
    run(
        &mut harness,
        r#"[{"op":"assert_node","test_id":"lightbox-failed","label_contains":""}]"#,
    );
    shoot(&mut harness, "lightbox-failed");
    run(&mut harness, r#"[{"op":"press_key","key":"escape"}]"#);
    assert!(harness.state().features.shell.lightbox.is_none());
}

#[test]
fn toasts_stack_by_kind_pause_under_the_pointer_and_dismiss() {
    let mut harness = harness(live());
    let state = harness.state_mut();
    state.set_success_toast("Saved the plan");
    state.set_error_toast_no_autofix(
        "The merge failed because the branch moved on while Roger was working",
    );
    state.set_warning_toast("Slack is not connected");
    let ids: Vec<u64> = state.features.shell.toasts.iter().map(|t| t.id).collect();
    let (notice, error) = (ids[0], ids[1]);
    run(
        &mut harness,
        &format!(
            r#"[
                {{"op":"assert_node","test_id":"toast-notices","label_contains":"Notifications"}},
                {{"op":"assert_node","test_id":"toast-errors","label_contains":"Error notifications"}},
                {{"op":"assert_node","test_id":"toast-{error}","label_contains":"Error"}},
                {{"op":"hover","test_id":"toast-{notice}-message"}}
            ]"#
        ),
    );
    let held = |harness: &Harness| {
        harness
            .state()
            .features
            .shell
            .toasts
            .iter()
            .map(|toast| toast.held)
            .collect::<Vec<_>>()
    };
    assert_eq!(held(&harness), [true, false, false]);
    shoot(&mut harness, "toasts");
    run(
        &mut harness,
        &format!(r#"[{{"op":"hover","test_id":"toast-{error}-message"}}]"#),
    );
    assert_eq!(held(&harness), [false, true, false]);
    run(
        &mut harness,
        &format!(
            r#"[
                {{"op":"click","test_id":"toast-{error}-dismiss"}},
                {{"op":"assert_absent","test_id":"toast-{error}"}}
            ]"#
        ),
    );
    assert_eq!(harness.state().features.shell.toasts.len(), 2);
}

#[test]
fn notifications_render_in_top_left_overlay_with_zero_layout_shift() {
    let mut state = AppState::demo();
    state.apply_action(UiAction::SetCanvasMode(roger_core::CanvasMode::Cards));
    let mut harness = harness(state);

    let baseline = harness.render_frame().unwrap();
    let card_before = baseline
        .ui_tree
        .find_by_test_id("active-deck-card")
        .expect("active-deck-card")
        .bounds;
    let header_before = baseline
        .ui_tree
        .find_by_test_id("deck-header")
        .expect("deck-header")
        .bounds;
    let launcher_before = baseline
        .ui_tree
        .find_by_test_id("launcher")
        .expect("launcher")
        .bounds;

    harness.state_mut().set_success_toast("Saved the plan");
    harness
        .state_mut()
        .set_warning_toast("Worker disconnected while syncing");
    harness.state_mut().set_error_toast_no_autofix(
        "The merge failed because the branch moved on while Roger was working",
    );
    let with_toasts = harness.render_frame().unwrap();
    let titlebar = with_toasts
        .ui_tree
        .find_by_test_id("titlebar")
        .expect("titlebar")
        .bounds;
    let toast_stack = with_toasts
        .ui_tree
        .find_by_test_id("toast-stack")
        .expect("toast-stack")
        .bounds;

    assert!(toast_stack.x <= 32.0, "expected top-left x, got {}", toast_stack.x);
    assert!(
        toast_stack.y >= titlebar.y + titlebar.height,
        "toast overlaps titlebar: {} < {}",
        toast_stack.y,
        titlebar.y + titlebar.height
    );
    assert_eq!(
        with_toasts
            .ui_tree
            .find_by_test_id("active-deck-card")
            .unwrap()
            .bounds,
        card_before
    );
    assert_eq!(
        with_toasts
            .ui_tree
            .find_by_test_id("deck-header")
            .unwrap()
            .bounds,
        header_before
    );
    assert_eq!(
        with_toasts
            .ui_tree
            .find_by_test_id("launcher")
            .unwrap()
            .bounds,
        launcher_before
    );
    shoot(&mut harness, "cards-toasts-overlay");

    harness
        .state_mut()
        .apply_action(UiAction::SetCanvasMode(roger_core::CanvasMode::Orbit25));
    let orbit_frame = harness.render_frame().unwrap();
    let orbit_toolbar = orbit_frame
        .ui_tree
        .find_by_test_id("orbit-toolbar")
        .expect("orbit-toolbar")
        .bounds;
    let orbit_toasts = orbit_frame
        .ui_tree
        .find_by_test_id("toast-stack")
        .expect("toast-stack")
        .bounds;
    assert!(orbit_toasts.x <= 32.0);
    assert!(
        orbit_toasts.y >= orbit_toolbar.y + orbit_toolbar.height,
        "toast overlaps orbit toolbar: {} < {}",
        orbit_toasts.y,
        orbit_toolbar.y + orbit_toolbar.height
    );
}

#[test]
fn a_backend_that_cannot_be_reached_says_why_and_offers_retry() {
    let mut state = AppState::empty_live("http://127.0.0.1:0", false);
    state.begin_load();
    state.load_failed("error sending request: connection refused");
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"connection-error","label_contains":"Connection error: error sending request"},
            {"op":"assert_node","test_id":"orchestrator-load-error","label_contains":"Couldn’t load Orchestrator"},
            {"op":"assert_absent","test_id":"orbit-ambient"}
        ]"#,
    );
    shoot(&mut harness, "load-error");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"orchestrator-retry"},
            {"op":"assert_node","test_id":"orchestrator-loading","label_contains":"Loading Orchestrator"}
        ]"#,
    );
    shoot(&mut harness, "loading");
}

#[test]
fn a_dropped_connection_shows_the_reconnecting_strip_after_a_moment() {
    let mut harness = harness(live());
    let state = harness.state_mut();
    state.tick(1_000_000);
    state.apply_bootstrap(Default::default());
    state.set_connection(roger_state::ConnectionStatus::Connected);
    state.set_connection(roger_state::ConnectionStatus::Reconnecting { attempt: 1 });
    run(
        &mut harness,
        r#"[{"op":"assert_absent","test_id":"connection-reconnecting"}]"#,
    );
    harness.state_mut().tick(1_002_000);
    run(
        &mut harness,
        r#"[{"op":"assert_node","test_id":"connection-reconnecting","label_contains":"Reconnecting to backend"}]"#,
    );
    shoot(&mut harness, "reconnecting");
}

#[test]
fn the_palette_is_driven_from_the_keyboard() {
    let mut state = live();
    state.projects = vec![roger_protocol::Project {
        id: "p1".into(),
        name: "atlas".into(),
        ticket_prefix: "AT".into(),
        color: "#3b82f6".into(),
        path: "/work/atlas".into(),
        ..Default::default()
    }];
    state.tasks = vec![roger_protocol::OrchTask {
        id: "a".into(),
        title: "Retry the upload".into(),
        project_id: Some("p1".into()),
        branch: Some("roger/retry-upload".into()),
        latest_summary: "Added a backoff to the upload and a test for it".into(),
        ..Default::default()
    }];
    let mut harness = harness(state);
    let open_search = if cfg!(target_os = "macos") {
        "cmd+k"
    } else {
        "ctrl+k"
    };
    run(
        &mut harness,
        &format!(r#"[{{"op":"press_key","key":"{open_search}"}}]"#),
    );
    run(
        &mut harness,
        r#"[
            {"op":"assert_focus","test_id":"search-input"},
            {"op":"assert_node","test_id":"search-hit-0","label_contains":"Retry the upload"}
        ]"#,
    );
    shoot(&mut harness, "search-recent");
    run(
        &mut harness,
        r#"[
            {"op":"type_text","text":"upload"},
            {"op":"assert_node","test_id":"search-tab-threads","label_contains":"Threads"},
            {"op":"assert_node","test_id":"search-hit-0","label_contains":"Retry the upload"}
        ]"#,
    );
    shoot(&mut harness, "search-query");
    run(
        &mut harness,
        r#"[
            {"op":"press_key","key":"tab"},
            {"op":"press_key","key":"tab"},
            {"op":"assert_node","test_id":"search-empty","label_contains":"No matching commands"}
        ]"#,
    );
    shoot(&mut harness, "search-empty");
    run(
        &mut harness,
        r#"[
            {"op":"press_key","key":"escape"},
            {"op":"wait","seconds":0.5},
            {"op":"assert_absent","test_id":"search-card"}
        ]"#,
    );
    run(
        &mut harness,
        &format!(r#"[{{"op":"press_key","key":"{open_search}"}}]"#),
    );
    run(
        &mut harness,
        r#"[
            {"op":"press_key","key":"down"},
            {"op":"press_key","key":"down"},
            {"op":"press_key","key":"up"},
            {"op":"press_key","key":"up"},
            {"op":"press_key","key":"enter"}
        ]"#,
    );
    assert_eq!(harness.state().inspector_task_id, None);
    assert_eq!(harness.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(harness.state().selected_task_id.as_deref(), Some("a"));
}

#[test]
fn the_attach_key_asks_for_the_focused_composers_draft() {
    let frame = harness(AppState::demo()).render_frame().unwrap();
    let context = KeyContext::new(&frame, Some("launcher-input"));
    let pick = ComposerAction::PickFiles {
        draft: "launcher".into(),
    };
    assert_eq!(context.attach, Some(pick.into()));
    assert_eq!(KeyContext::new(&frame, Some("search-input")).attach, None);
}

#[test]
fn plain_hides_the_orbit_on_the_view_it_is_on_and_brings_it_back() {
    let mut harness = harness(live());
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"orbit-ambient"},
            {"op":"click","test_id":"orbit-plain-btn"},
            {"op":"assert_absent","test_id":"orbit-ambient"},
            {"op":"assert_node","test_id":"orbit-plain-btn"}
        ]"#,
    );
    let state = harness.state();
    assert!(state.prefs.plain_view);
    assert_eq!(state.canvas_mode, roger_core::CanvasMode::Orbit25);
    shoot(&mut harness, "orbit-plain");

    dispatch(
        &mut harness,
        UiAction::SetCanvasMode(roger_core::CanvasMode::Cards),
    );
    run(
        &mut harness,
        r#"[{"op":"assert_absent","test_id":"orbit-ambient"}]"#,
    );

    dispatch(
        &mut harness,
        UiAction::SetCanvasMode(roger_core::CanvasMode::Orbit25),
    );
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"orbit-plain-btn"},
            {"op":"assert_node","test_id":"orbit-ambient"}
        ]"#,
    );
    assert!(!harness.state().prefs.plain_view);
}

fn running_thread() -> OrchTask {
    OrchTask {
        id: "otask_1".into(),
        title: "Price the basket".into(),
        status: OrchTaskStatus::Running,
        ..OrchTask::default()
    }
}

#[test]
fn dragging_a_robot_turns_the_orbit_and_opens_nothing() {
    let mut state = live();
    state.tasks = vec![running_thread()];
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[{"op":"drag","from":"orbit-bot-otask_1","to":"orbit-plain-btn"}]"#,
    );
    let state = harness.state();
    assert!(state.features.canvas.orbit_turn.abs() > 0.1);
    assert_eq!(state.inspector_task_id, None);
    assert_eq!(state.selected_task_id, None);
    assert!(!state.prefs.plain_view);

    let turned = state.features.canvas.orbit_turn;
    run(
        &mut harness,
        r#"[{"op":"drag","from":"orbit-ambient","to":"orbit-plain-btn"}]"#,
    );
    assert!((harness.state().features.canvas.orbit_turn - turned).abs() > 0.1);
}

#[test]
fn shift_clicking_a_robot_attaches_its_thread_instead_of_opening_it() {
    let mut state = live();
    state.tasks = vec![running_thread()];
    let mut harness = harness(state);
    let drawn = harness.render_frame().expect("a frame");
    let bot = drawn
        .ui_tree
        .find_by_test_id("orbit-bot-otask_1")
        .expect("the robot");
    let at = roger_core::Point::new(
        bot.bounds.x + bot.bounds.width / 2.0,
        bot.bounds.y + bot.bounds.height / 2.0,
    );
    let modifiers = roger_core::Modifiers {
        shift: true,
        ..Default::default()
    };
    let button = PointerButton::Primary;
    for event in [
        InputEvent::PointerMove(at),
        InputEvent::PointerDown {
            point: at,
            button,
            modifiers,
        },
        InputEvent::PointerUp { point: at, button },
    ] {
        harness.send(event).expect("input");
    }
    harness.render_frame().expect("a frame");
    frame(&mut harness);
    let state = harness.state();
    let launcher = roger_state::features::composer::LAUNCHER_DRAFT;
    assert_eq!(
        state.features.composer.extras[launcher].context[0].ref_id,
        "otask_1"
    );
    assert_eq!(state.inspector_task_id, None);
}

#[test]
fn a_waiting_reply_is_opened_by_clicking_roger() {
    let mut state = live();
    state.features.cards.reply_cards = vec![ReplyCard {
        id: "reply_1".into(),
        ..ReplyCard::default()
    }];
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"orbit-roger","label_contains":"Roger replied"},
            {"op":"click","test_id":"orbit-roger"}
        ]"#,
    );
    frame(&mut harness);
    let state = harness.state();
    assert_eq!(state.canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(
        state.deck_cards()[state.selected_deck_index].id,
        "reply:reply_1"
    );
    shoot(&mut harness, "orbit-reply-opened");

    dispatch(
        &mut harness,
        UiAction::SetCanvasMode(roger_core::CanvasMode::Orbit25),
    );
    shoot(&mut harness, "orbit-reply");
}

fn centre_of(harness: &mut Harness, test_id: &str) -> Option<(f32, f32)> {
    let drawn = harness.render_frame().expect("a frame");
    let bounds = drawn.ui_tree.find_by_test_id(test_id)?.bounds;
    Some((
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    ))
}

#[test]
fn a_merged_thread_flies_home_and_stops_being_clickable() {
    let mut state = live();
    state.tasks = vec![running_thread()];
    let mut harness = harness(state);
    harness.allow_motion();
    assert!(centre_of(&mut harness, "orbit-bot-otask_1").is_some());

    let mut done = running_thread();
    done.status = OrchTaskStatus::Completed;
    done.merged_at = Some("2026-12-26T00:00:00Z".into());
    harness
        .state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task: done,
        }));
    assert_eq!(centre_of(&mut harness, "orbit-bot-otask_1"), None);
    run(&mut harness, r#"[{"op":"wait","seconds":0.7}]"#);
    shoot(&mut harness, "orbit-merging");
    assert_eq!(centre_of(&mut harness, "orbit-bot-otask_1"), None);
}

#[test]
fn a_new_thread_is_built_above_roger_before_it_flies_to_its_planet() {
    let mut harness = harness(live());
    harness.allow_motion();
    frame(&mut harness);
    harness
        .state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated {
            task: running_thread(),
        }));
    let built = centre_of(&mut harness, "orbit-bot-otask_1").expect("the robot");
    run(&mut harness, r#"[{"op":"wait","seconds":0.6}]"#);
    assert_eq!(centre_of(&mut harness, "orbit-bot-otask_1"), Some(built));
    shoot(&mut harness, "orbit-forging");
    run(&mut harness, r#"[{"op":"wait","seconds":3.0}]"#);
    let landed = centre_of(&mut harness, "orbit-bot-otask_1").expect("the robot");
    assert!((landed.0 - built.0).hypot(landed.1 - built.1) > 40.0);
}

#[test]
fn sibling_robot_glides_instead_of_snapping_when_another_arrives() {
    let mut state = live();
    state.projects = vec![roger_protocol::Project {
        id: "p1".into(),
        name: "atlas".into(),
        ticket_prefix: "AT".into(),
        path: "/work/atlas".into(),
        ..Default::default()
    }];
    let mut first = running_thread();
    first.project_id = Some("p1".into());
    let mut second = running_thread();
    second.id = "otask_2".into();
    second.title = "Check the shelves".into();
    second.project_id = Some("p1".into());
    state.tasks = vec![first, second];
    state.sync_orbit_state();

    let mut harness = harness(state);
    harness.allow_motion();
    let before = centre_of(&mut harness, "orbit-bot-otask_2").expect("second robot");

    let mut third = running_thread();
    third.id = "otask_3".into();
    third.title = "Label the jars".into();
    third.project_id = Some("p1".into());
    harness
        .state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated {
            task: third,
        }));

    let immediate = centre_of(&mut harness, "orbit-bot-otask_2").expect("second robot right after");
    assert!((immediate.0 - before.0).hypot(immediate.1 - before.1) < 12.0);

    run(&mut harness, r#"[{"op":"wait","seconds":1.5}]"#);
    let settled = centre_of(&mut harness, "orbit-bot-otask_2").expect("second robot settled");
    assert!((settled.0 - before.0).hypot(settled.1 - before.1) > 12.0);
}

#[test]
fn a_robot_flies_when_it_changes_planet_or_pose() {
    let mut state = live();
    state.projects = vec![
        roger_protocol::Project {
            id: "p1".into(),
            name: "alpha".into(),
            ticket_prefix: "AL".into(),
            path: "/work/alpha".into(),
            ..Default::default()
        },
        roger_protocol::Project {
            id: "p2".into(),
            name: "beta".into(),
            ticket_prefix: "BE".into(),
            path: "/work/beta".into(),
            ..Default::default()
        },
    ];
    let mut task = running_thread();
    task.project_id = Some("p1".into());
    state.tasks = vec![task.clone()];
    state.sync_orbit_state();

    let mut harness = harness(state);
    harness.allow_motion();
    let start = centre_of(&mut harness, "orbit-bot-otask_1").expect("at planet 1");

    task.project_id = Some("p2".into());
    task.status = OrchTaskStatus::Completed;
    harness
        .state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task,
        }));
    frame(&mut harness);

    run(&mut harness, r#"[{"op":"wait","seconds":0.75}]"#);
    let mid = centre_of(&mut harness, "orbit-bot-otask_1").expect("mid-flight");
    run(&mut harness, r#"[{"op":"wait","seconds":1.0}]"#);
    let end = centre_of(&mut harness, "orbit-bot-otask_1").expect("at planet 2");

    assert!((end.0 - start.0).hypot(end.1 - start.1) > 80.0);
    assert!((mid.0 - start.0).hypot(mid.1 - start.1) > 20.0);
    assert!((mid.0 - end.0).hypot(mid.1 - end.1) > 20.0);
}

#[test]
fn empty_orbit_renders_roger_with_no_planets() {
    let mut harness = harness(live());
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"orbit-ambient"},
            {"op":"assert_node","test_id":"orbit-repos-btn","label_contains":"0 repos"},
            {"op":"assert_absent","test_id":"orbit-planet-0"}
        ]"#,
    );
    shoot(&mut harness, "orbit-empty");
}

#[test]
fn orbit_style_menu_switches_between_25d_orbit_and_25d_light() {
    let mut harness = harness(live());
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"orbit-status-pill"},
            {"op":"click","test_id":"orbit-settings"},
            {"op":"click","test_id":"orbit-style-light"},
            {"op":"assert_absent","test_id":"orbit-status-pill"}
        ]"#,
    );
    assert_eq!(
        harness.state().canvas_style,
        roger_core::CanvasStyle::Orbit25Light
    );
    assert_eq!(
        harness.state().prefs.orbit_style.as_deref(),
        Some("orbit25light")
    );

    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"orbit-settings"},
            {"op":"click","test_id":"orbit-style-25d"},
            {"op":"assert_node","test_id":"orbit-status-pill"}
        ]"#,
    );
    assert_eq!(
        harness.state().canvas_style,
        roger_core::CanvasStyle::Orbit25
    );
    assert_eq!(
        harness.state().prefs.orbit_style.as_deref(),
        Some("orbit25")
    );
}

#[test]
fn models_modal_renders_and_patches_chat_model_slot() {
    let mut state = AppState::demo();
    state.settings_open = true;
    state.settings_section = roger_core::SettingsSection::Providers;
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"orch-tiers"},
            {"op":"assert_node","test_id":"orch-dispatch-model"},
            {"op":"assert_node","test_id":"orch-3d_design-model"},
            {"op":"assert_node","test_id":"orch-chat-model"},
            {"op":"assert_node","test_id":"orch-chat-effort"},
            {"op":"assert_node","test_id":"orch-chat_fast-model"},
            {"op":"assert_node","test_id":"orch-chat_fast-effort"},
            {"op":"assert_node","test_id":"orch-define-model"},
            {"op":"assert_node","test_id":"orch-define-effort"},
            {"op":"click","test_id":"orch-chat-effort"},
            {"op":"click","test_id":"orch-chat-effort-high"},
            {"op":"click","test_id":"orch-chat_fast-effort"},
            {"op":"click","test_id":"orch-chat_fast-effort-low"},
            {"op":"click","test_id":"orch-define-effort"},
            {"op":"click","test_id":"orch-define-effort-medium"}
        ]"#,
    );
    let settings = harness.state().settings.as_ref().expect("settings");
    assert_eq!(settings.orchestration_chat_agent, "agy");
    assert!(
        settings.orchestration_chat_model.ends_with("-high"),
        "expected chat model to switch to high effort, got {}",
        settings.orchestration_chat_model
    );
    assert_eq!(settings.orchestration_chat_fast_agent, "agy");
    assert!(
        settings.orchestration_chat_fast_model.ends_with("-low"),
        "expected chat_fast model to switch to low effort, got {}",
        settings.orchestration_chat_fast_model
    );
    assert_eq!(settings.orchestration_define_agent, "agy");
    assert!(
        settings.orchestration_define_model.ends_with("-medium"),
        "expected define model to switch to medium effort, got {}",
        settings.orchestration_define_model
    );

    harness.state_mut().connection = roger_state::ConnectionStatus::Connected;
    let effects = harness.state_mut().apply_action(
        roger_core::SettingsAction::PickTier {
            profile: roger_core::FallbackProfile::All,
            pick: roger_core::TierPick::Effort {
                tier: "chat".into(),
                effort: "medium".into(),
            },
        }
        .into(),
    );
    let patched = effects.iter().any(|effect| match effect {
        roger_state::BackendEffect::Api(cmd) => matches!(
            cmd.as_ref(),
            roger_protocol::ApiCommand::Settings(roger_protocol::SettingsCommand::Patch { patch })
                if patch.get("orchestration_chat_agent").and_then(|v| v.as_str()) == Some("agy")
                    && patch
                        .get("orchestration_chat_model")
                        .and_then(|v| v.as_str())
                        .is_some_and(|m| m.ends_with("-medium"))
        ),
        _ => false,
    });
    assert!(patched, "expected chat tier effort change to patch orchestration_chat_model");
}

#[test]
fn work_type_index_shows_active_preset_model_and_updates_on_switch() {
    let mut state = AppState::demo();
    state.settings_open = true;
    state.settings_section = roger_core::SettingsSection::Providers;
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"work-type-index"},
            {"op":"assert_node","test_id":"work-type-slot-easy","label":"Easy · Gemini Helium (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-medium","label":"Medium · Gemini Neon (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-hard","label":"Hard · Gemini Neon (High)"},
            {"op":"assert_node","test_id":"work-type-slot-hardest","label":"Hardest · Claude Opus (High)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_build","label":"3D Build · Claude Opus (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_design","label":"3D Design · Claude Opus (High)"},
            {"op":"click","test_id":"orch-preset"},
            {"op":"click","test_id":"orch-preset-option-builtin:gemini"},
            {"op":"assert_node","test_id":"work-type-slot-easy","label":"Easy · Gemini Helium (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-medium","label":"Medium · Gemini Neon (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-hard","label":"Hard · Gemini Neon (High)"},
            {"op":"assert_node","test_id":"work-type-slot-hardest","label":"Hardest · Gemini Neon (Extra High)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_build","label":"3D Build · Gemini Neon (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_design","label":"3D Design · Gemini Neon (High)"},
            {"op":"click","test_id":"orch-preset"},
            {"op":"click","test_id":"orch-preset-option-builtin:claude"},
            {"op":"assert_node","test_id":"work-type-slot-easy","label":"Easy · Claude Sonnet (Low)"},
            {"op":"assert_node","test_id":"work-type-slot-medium","label":"Medium · Claude Sonnet (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-hard","label":"Hard · Claude Opus (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-hardest","label":"Hardest · Claude Opus (High)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_build","label":"3D Build · Claude Opus (Medium)"},
            {"op":"assert_node","test_id":"work-type-slot-3d_design","label":"3D Design · Claude Opus (High)"}
        ]"#,
    );
}
