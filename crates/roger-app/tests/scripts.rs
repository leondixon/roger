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

const SCRIPT: &str =
    "#!/usr/bin/env bash\n# say hello\nset -euo pipefail\nname=\"orchard\"\necho \"hello $name\"\n";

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

fn script() -> OrchArtifact {
    OrchArtifact {
        id: "a1".into(),
        task_id: "t1".into(),
        kind: "doc".into(),
        title: "hello.sh".into(),
        path: Some("/tmp/orchard/hello.sh".into()),
        content: Some(SCRIPT.into()),
        ..Default::default()
    }
}

fn live(read_only: bool) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, read_only);
    state.connection = ConnectionStatus::Connected;
    state.tasks = vec![OrchTask {
        id: "t1".into(),
        title: "Greeting".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    }];
    state.artifacts = vec![script()];
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Artifacts,
    });
    state.take_effects();
    state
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
                assert_eq!(id, "term9");
                Some(data.as_str())
            }
            _ => None,
        })
        .collect()
}

fn requests(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ApiCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .filter(|command| {
            matches!(
                command,
                ApiCommand::Artifact(ArtifactCommand::RunInTerminal { .. }) | ApiCommand::Run(_)
            )
        })
        .collect()
}

fn click(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
}

fn launch(cwd: Option<&str>) -> ApiCommand {
    ArtifactCommand::RunInTerminal {
        artifact_id: "a1".into(),
        body: RunArtifactTerminalBody {
            cwd: cwd.map(str::to_string),
            skip_helium: Some(cwd.is_some()),
            cols: Some(100),
            rows: Some(28),
        },
    }
    .into()
}

fn started() -> Value {
    json!({
        "session": { "id": "term9", "cwd": "/tmp/orchard", "status": "running" },
        "cwd_source": "workspace", "interpreter": "bash", "script_name": "hello.sh"
    })
}

fn read() -> ApiCommand {
    RunCommand::TerminalBuffer { id: "term9".into() }.into()
}

fn delete() -> ApiCommand {
    RunCommand::DeleteTerminal { id: "term9".into() }.into()
}

fn running(app: &mut TestHarness<impl ViewRenderer>) {
    click(app, "script-run");
    assert_eq!(requests(app), [launch(None)]);
    answer(app.state_mut(), launch(None), started());
    app.render_frame().unwrap();
    assert_eq!(requests(app), [read()]);
    let data = base64::engine::general_purpose::STANDARD.encode("hello orchard\r\n$ ");
    answer(
        app.state_mut(),
        read(),
        json!({ "id": "term9", "data_b64": data, "status": "running", "exit_code": null }),
    );
}

#[test]
fn a_script_is_shown_and_copied_but_never_runs_by_itself() {
    let mut app = harness(live(false));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "script-safety", "label_contains": "never auto-runs" },
            { "op": "assert_node", "test_id": "script-path", "label_contains": "/tmp/orchard/hello.sh" },
            { "op": "assert_node", "test_id": "script-lines", "label_contains": "6 lines" },
            { "op": "assert_absent", "test_id": "script-toolbar" }
        ]),
    );
    shots(&mut app, "script-source");
    assert!(requests(&mut app).is_empty());
    click(&mut app, "script-copy-command");
    click(&mut app, "script-copy-content");
    let copied: Vec<_> = app
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Native(NativeAction::CopyText(text)) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(copied, ["bash /tmp/orchard/hello.sh", SCRIPT]);
}

#[test]
fn script_lines_can_be_selected_and_copied() {
    let mut app = harness(live(false));
    run(
        &mut app,
        json!([
            { "op": "drag", "from": "script-line-1", "to": "script-line-3" },
            { "op": "press_key", "key": "cmd+c" }
        ]),
    );
    let copied = app.clipboard_mut().text.clone().unwrap_or_default();
    assert!(copied.contains("# say hello\nset -euo pipefail"), "{copied:?}");
}

#[test]
fn run_stop_and_rerun_act_on_this_script() {
    let mut app = harness(live(false));
    running(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "script-status", "label_contains": "Running" },
            { "op": "assert_node", "test_id": "script-folder", "value_contains": "Task workspace: /tmp/orchard" },
            { "op": "assert_focus", "test_id": "terminal-screen:term9" },
            { "op": "assert_absent", "test_id": "script-run" }
        ]),
    );
    shots(&mut app, "script-running");
    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "type_text", "text": "y" },
            { "op": "press_key", "key": "Escape" }
        ]),
    );
    click(&mut app, "script-stop");
    assert_eq!(typed(&app.take_effects()), "y\x1b\x03");

    app.state_mut()
        .apply_server_event(ServerEvent::TerminalExit {
            id: "term9".into(),
            exit_code: Some(0),
        });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "script-status", "label_contains": "Exited 0" },
            { "op": "assert_absent", "test_id": "script-stop" }
        ]),
    );
    shots(&mut app, "script-done");
    app.take_effects();
    click(&mut app, "script-rerun");
    assert_eq!(requests(&mut app), [launch(Some("/tmp/orchard")), delete()]);
}

#[test]
fn leaving_the_script_ends_its_terminal() {
    for leave in ["script-close", "script-done", "inspector-close", "tab"] {
        let mut app = harness(live(false));
        running(&mut app);
        app.state_mut()
            .apply_server_event(ServerEvent::TerminalExit {
                id: "term9".into(),
                exit_code: Some(0),
            });
        app.render_frame().unwrap();
        app.take_effects();
        match leave {
            "tab" => {
                app.state_mut()
                    .apply_action(UiAction::SelectInspectorTab(InspectorTab::Activity));
                let effects = app.state_mut().take_effects();
                assert!(effects.contains(&BackendEffect::Api(Box::new(delete()))));
                continue;
            }
            test_id => click(&mut app, test_id),
        }
        assert_eq!(requests(&mut app), [delete()], "{leave}");
        assert_eq!(app.state().features.scripts.run, None);
    }
}

#[test]
fn a_reply_that_arrives_after_leaving_ends_the_program() {
    let mut app = harness(live(false));
    click(&mut app, "script-run");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "script-starting", "label_contains": "Starting interactive terminal" }]),
    );
    click(&mut app, "script-close");
    app.take_effects();
    answer(app.state_mut(), launch(None), started());
    let effects = app.state_mut().take_effects();
    assert_eq!(effects, [BackendEffect::Api(Box::new(delete()))]);
}

#[test]
fn a_failed_start_offers_another_go() {
    let mut app = harness(live(false));
    click(&mut app, "script-run");
    app.take_effects();
    app.state_mut().apply_failure(
        &launch(None),
        &roger_state::ApiError::local("script file is gone"),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "script-error", "value_contains": "script file is gone" }]),
    );
    shots(&mut app, "script-error");
    app.take_effects();
    click(&mut app, "script-retry");
    assert_eq!(requests(&mut app), [launch(None)]);
}

#[test]
fn read_only_mode_runs_nothing() {
    let mut app = harness(live(true));
    click(&mut app, "script-run");
    assert!(requests(&mut app).is_empty());
    assert_eq!(app.state().features.scripts.run, None);
}
