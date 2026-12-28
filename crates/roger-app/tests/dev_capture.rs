#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, CaptureState, CaptureStatus, NativeEvent, ResolvedTokens, Size, TextMeasurer,
    ViewMode,
};
use roger_kit::Interaction;
use roger_state::AppState;
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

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

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(1280.0, 820.0));
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

#[test]
fn dev_capture_pill_hidden_outside_dev_mode() {
    let mut state = AppState::demo();
    state.dev_mode = false;
    state.dev_backend_status.enabled = false;
    let mut app = harness(state);
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("dev-capture-pill"));
    assert!(!tree.contains("dev-capture-screenshot"));
    assert!(!tree.contains("dev-capture-record"));
}

#[test]
fn dev_capture_pill_visible_in_dev_mode_and_passes_clicks_through() {
    let mut state = AppState::demo();
    state.dev_mode = true;
    state.canvas_mode = CanvasMode::Cards;
    let mut app = harness(state);

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dev-capture-pill" },
            { "op": "assert_node", "test_id": "dev-capture-screenshot" },
            { "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Record" },
            { "op": "click", "test_id": "open-settings-btn" },
            { "op": "assert_node", "test_id": "settings-modal" },
            { "op": "press_key", "key": "escape" }
        ]),
    );

    let task_id = app.state().tasks[0].id.clone();
    app.state_mut().inspector_task_id = Some(task_id.clone());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "inspector-close" },
            { "op": "assert_node", "test_id": "dev-capture-pill" }
        ]),
    );
    let dev_frame = app.render_frame().unwrap();
    let header = dev_frame
        .ui_tree
        .find_by_test_id("inspector-header")
        .unwrap()
        .bounds;
    let close_dev = dev_frame
        .ui_tree
        .find_by_test_id("inspector-close")
        .unwrap()
        .bounds;
    let pill = dev_frame
        .ui_tree
        .find_by_test_id("dev-capture-pill")
        .unwrap()
        .bounds;
    assert!(
        pill.x >= close_dev.x + close_dev.width - 0.5,
        "dev capture pill should be to the right of Esc/close: close={close_dev:?}, pill={pill:?}"
    );
    assert!(
        pill.y >= header.y - 0.5 && pill.y + pill.height <= header.y + header.height + 0.5,
        "dev capture pill should be docked inside inspector header: header={header:?}, pill={pill:?}"
    );

    app.state_mut().dev_mode = false;
    app.state_mut().dev_backend_status.enabled = false;
    let prod_frame = app.render_frame().unwrap();
    let close_prod = prod_frame
        .ui_tree
        .find_by_test_id("inspector-close")
        .unwrap()
        .bounds;
    assert!(
        close_dev.x < close_prod.x - 10.0,
        "Esc/close should shift left when dev capture is docked: dev={close_dev:?}, prod={close_prod:?}"
    );

    app.state_mut().dev_mode = true;
    run(&mut app, json!([{ "op": "click", "test_id": "inspector-close" }]));
    assert!(app.state().inspector_task_id.is_none());
}

#[test]
fn dev_capture_record_button_reflects_capture_states() {
    let mut state = AppState::demo();
    state.dev_mode = true;
    state.now_ms = 10_000;
    let mut app = harness(state);

    app.state_mut().apply_native_event(NativeEvent::Capture(CaptureStatus {
        state: CaptureState::Recording,
        started_at_ms: Some(3_000),
        max_duration_secs: 60,
    }));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Stop recording (0:07)" }
        ]),
    );

    app.state_mut().apply_native_event(NativeEvent::Capture(CaptureStatus {
        state: CaptureState::Encoding,
        started_at_ms: None,
        max_duration_secs: 60,
    }));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Saving recording" }
        ]),
    );
    let tree = app.render_frame().unwrap().ui_tree;
    assert!(tree.find_by_test_id("dev-capture-record").unwrap().disabled);
    assert!(tree.find_by_test_id("dev-capture-screenshot").unwrap().disabled);

    app.state_mut()
        .apply_native_event(NativeEvent::Capture(CaptureStatus::default()));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Record" }
        ]),
    );
    let tree = app.render_frame().unwrap().ui_tree;
    assert!(!tree.find_by_test_id("dev-capture-record").unwrap().disabled);
    assert!(!tree.find_by_test_id("dev-capture-screenshot").unwrap().disabled);
}

#[test]
fn headless_dev_capture_end_to_end() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_roger-app"))
        .args(["--demo", "--headless", "--stdin-steps", "--size", "960x640"])
        .env("ROGER_DEV", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let steps = [
        json!({ "op": "assert_node", "test_id": "dev-capture-screenshot" }),
        json!({ "op": "click", "test_id": "dev-capture-screenshot" }),
        json!({ "op": "assert_node", "test_id": "toast-notices" }),
        json!({ "op": "click", "test_id": "dev-capture-record" }),
        json!({ "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Stop recording" }),
        json!({ "op": "wait", "seconds": 0.2 }),
        json!({ "op": "click", "test_id": "dev-capture-record" }),
        json!({ "op": "assert_node", "test_id": "dev-capture-record", "label_contains": "Record" }),
    ];

    {
        let mut stdin = child.stdin.take().unwrap();
        for step in &steps {
            writeln!(stdin, "{step}").unwrap();
        }
    }

    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "headless dev capture script failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
