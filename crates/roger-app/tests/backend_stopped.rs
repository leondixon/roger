use roger_core::{ResolvedTokens, Size, TextMeasurer, ViewMode};
use roger_kit::Interaction;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::json;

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

#[test]
fn a_stopped_backend_says_why_and_offers_a_restart() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Offline("connection refused".into());
    state.set_backend_stopped(Some("It kept crashing, even after 3 restarts.".into()));
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.run_script_json(
        &json!([
            { "op": "assert_node", "test_id": "backend-stopped", "label_contains": "Roger's backend stopped: It kept crashing" },
            { "op": "assert_node", "test_id": "backend-restart", "label_contains": "Restart" },
            { "op": "assert_absent", "test_id": "connection-error" },
            { "op": "assert_absent", "test_id": "connection-reconnecting" }
        ])
        .to_string(),
    )
    .unwrap();
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        for theme in ["Dark", "Light"] {
            let path = format!("{folder}/backend-stopped-{}.png", theme.to_lowercase());
            app.run_script_json(
                &json!([{ "op": "set_theme", "theme": theme }, { "op": "shot", "path": path }])
                    .to_string(),
            )
            .unwrap();
        }
    }
    app.take_effects();

    app.click_test_id("backend-restart").unwrap();
    assert_eq!(app.take_effects(), [BackendEffect::RestartBackend]);
    app.run_script_json(r#"[{ "op": "assert_absent", "test_id": "backend-stopped" }]"#)
        .unwrap();
    assert_eq!(app.state().backend_stopped(), None);
}
