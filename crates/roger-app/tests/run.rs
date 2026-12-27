#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use base64::Engine;
use roger_core::{
    InspectorTab, NativeAction, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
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

fn answer(state: &mut AppState, command: impl Into<ApiCommand>, body: Value) {
    let command = command.into();
    let response = command.decode(body).unwrap();
    state.apply_response(&command, response);
}

fn test_run(status: &str) -> Value {
    json!({
        "id": "run1", "task_id": "t1", "terminal_id": "term1", "target_id": "dev",
        "label": "Dev server", "command": "echo ready", "cwd": "/tmp/orchard",
        "source": "project", "status": status, "detected_url": "http://localhost:5173/"
    })
}

fn output(text: &str, status: &str) -> Value {
    json!({
        "id": "term1",
        "data_b64": base64::engine::general_purpose::STANDARD.encode(text),
        "status": status,
        "exit_code": if status == "running" { Value::Null } else { json!(0) }
    })
}

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.tasks = vec![OrchTask {
        id: "t1".into(),
        title: "Till rounding".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    }];
    state
}

fn open_run_tab(state: &mut AppState) {
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Run,
    });
    state.take_effects();
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shots(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    for theme in ["Dark", "Light"] {
        let path = format!("{folder}/{name}-{}.png", theme.to_lowercase());
        run(
            app,
            json!([{ "op": "set_theme", "theme": theme }, { "op": "shot", "path": path }]),
        );
    }
}

fn typed(effects: &[BackendEffect]) -> String {
    effects
        .iter()
        .filter_map(|effect| match effect {
            BackendEffect::Socket(ClientWsMessage::TerminalInput { id, data }) => {
                assert_eq!(id, "term1");
                Some(data.as_str())
            }
            _ => None,
        })
        .collect()
}

fn commands(effects: Vec<BackendEffect>) -> Vec<RunCommand> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Run(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn running() -> AppState {
    let mut state = live();
    open_run_tab(&mut state);
    answer(
        &mut state,
        RunCommand::Current {
            task_id: "t1".into(),
        },
        json!({ "run": test_run("running") }),
    );
    answer(
        &mut state,
        RunCommand::TerminalBuffer { id: "term1".into() },
        output(
            "$ echo ready\r\n\x1b[32mready\x1b[0m on http://localhost:5173/\r\n$ ",
            "running",
        ),
    );
    state.take_effects();
    state
}

#[test]
fn the_run_tab_shows_its_output_and_takes_typing() {
    let mut app = harness(running());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "run-status", "label_contains": "Running" },
            { "op": "assert_node", "test_id": "run-command", "label_contains": "echo ready" },
            { "op": "assert_focus", "test_id": "terminal-screen:term1" }
        ]),
    );
    shots(&mut app, "run-live");
    let effects = app.take_effects();
    assert!(effects.iter().any(|effect| matches!(
        effect,
        BackendEffect::Socket(ClientWsMessage::TerminalResize { id, cols, rows })
            if id == "term1" && *cols > 40 && *rows > 10
    )));
    run(
        &mut app,
        json!([
            { "op": "type_text", "text": "echo hi" },
            { "op": "press_key", "key": "Enter" },
            { "op": "press_key", "key": "Tab" },
            { "op": "press_key", "key": "ctrl+c" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_node", "test_id": "run-view" }
        ]),
    );
    assert_eq!(typed(&app.take_effects()), "echo hi\r\t\x03\x1b");
}

#[test]
fn paste_select_and_copy_use_the_terminal() {
    let mut app = harness(running());
    app.clipboard_mut().text = Some("echo pasted".into());
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "cmd+v" },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "press_key", "key": "cmd+c" }
        ]),
    );
    let effects = app.take_effects();
    assert_eq!(typed(&effects), "echo pasted");
    assert!(effects.iter().any(|effect| matches!(
        effect,
        BackendEffect::Native(NativeAction::CopyText(text))
            if text.contains("ready on http://localhost:5173/")
    )));
}

#[test]
fn restart_stop_open_and_back_act_on_this_run() {
    let mut app = harness(running());
    app.take_effects();
    run(&mut app, json!([{ "op": "click", "test_id": "run-stop" }]));
    assert_eq!(
        commands(app.take_effects()),
        [RunCommand::Stop {
            task_id: "t1".into(),
            run_id: Some("run1".into())
        }]
    );
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "run-restart" }]),
    );
    assert_eq!(
        commands(app.take_effects()),
        [RunCommand::Start {
            task_id: "t1".into(),
            body: StartTaskTestRunBody {
                target_id: Some("dev".into()),
                command: Some("echo ready".into()),
                label: Some("Dev server".into()),
                url: Some("http://localhost:5173/".into()),
                source: Some(RunTargetSource::Project),
                ..Default::default()
            },
        }]
    );
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "run-open-url" }]),
    );
    assert!(app
        .take_effects()
        .contains(&BackendEffect::Native(NativeAction::OpenExternal(
            "http://localhost:5173/".into()
        ))));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "run-back" },
            { "op": "assert_absent", "test_id": "thread-inspector" }
        ]),
    );
    assert!(commands(app.take_effects()).is_empty());
}

#[test]
fn an_ended_run_reads_as_ended_and_escape_closes() {
    let mut state = running();
    state.apply_server_event(ServerEvent::TerminalExit {
        id: "term1".into(),
        exit_code: Some(2),
    });
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "run-status", "label_contains": "Exited 2" },
            { "op": "assert_absent", "test_id": "run-stop" }
        ]),
    );
    shots(&mut app, "run-ended");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "thread-inspector" }
        ]),
    );
}

#[test]
fn loading_empty_and_failed_states_say_what_is_happening() {
    let mut state = live();
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Run,
    });
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "run-loading", "label_contains": "Loading test run" }]),
    );
    shots(&mut app, "run-loading");

    let mut state = live();
    open_run_tab(&mut state);
    answer(
        &mut state,
        RunCommand::Current {
            task_id: "t1".into(),
        },
        json!({ "run": null }),
    );
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "run-empty", "label_contains": "No active test run" }]),
    );
    shots(&mut app, "run-empty");

    let mut state = live();
    open_run_tab(&mut state);
    answer(
        &mut state,
        RunCommand::Current {
            task_id: "t1".into(),
        },
        json!({ "run": test_run("running") }),
    );
    state.apply_failure(
        &RunCommand::TerminalBuffer { id: "term1".into() }.into(),
        &roger_state::ApiError::local("terminal session not found"),
    );
    state.clear_toast();
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "terminal-error", "value_contains": "not found" }]),
    );
    shots(&mut app, "run-error");
    app.take_effects();
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "terminal-retry" }]),
    );
    assert_eq!(
        commands(app.take_effects()),
        [RunCommand::TerminalBuffer { id: "term1".into() }]
    );
}
