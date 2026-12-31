#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{ResolvedTokens, Size, TextMeasurer, ViewMode};
use roger_kit::Interaction;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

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

fn app(width: f32, height: f32) -> TestHarness<impl ViewRenderer> {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(width, height));
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn bounds(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> roger_core::Rect {
    let frame = app.render_frame().unwrap();
    let node = frame.ui_tree.find_by_test_id(test_id);
    node.unwrap_or_else(|| panic!("no node {test_id}")).bounds
}

#[test]
fn start_thread_stays_on_screen_with_more_options_open() {
    for (width, height) in [(320.0, 568.0), (390.0, 844.0)] {
        let mut app = app(width, height);
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "compact-new-thread" },
                { "op": "click", "test_id": "launcher-input" },
                { "op": "type_text", "text": "Add a guava" }
            ]),
        );
        let start = bounds(&mut app, "new-thread-start-button");
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "new-thread-more-options" },
                { "op": "wait", "seconds": 0.3 },
                { "op": "assert_node", "test_id": "launcher-preset" }
            ]),
        );
        assert_eq!(bounds(&mut app, "new-thread-start-button"), start);
        assert!(start.y + start.height <= height, "{start:?}");
        let options = bounds(&mut app, "new-thread-options");
        assert!(options.y + options.height <= start.y, "{options:?} {start:?}");
        if let Ok(dir) = std::env::var("ROGER_SHOTS") {
            let path = format!("{dir}/sheet-{width}.png");
            run(&mut app, json!([{ "op": "shot", "path": path }]));
        }
        run(
            &mut app,
            json!([{ "op": "scroll", "test_id": "new-thread-more-options", "dy": -600.0 }]),
        );
        let field = bounds(&mut app, "launcher-pill");
        let header = bounds(&mut app, "new-thread-header");
        assert!(field.y >= header.y + header.height, "{field:?} {header:?}");
        run(&mut app, json!([{ "op": "click", "test_id": "new-thread-start-button" }]));
        assert!(!app.take_effects().is_empty());
    }
}
