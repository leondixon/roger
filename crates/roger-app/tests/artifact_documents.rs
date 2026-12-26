use roger_core::{
    ArtifactsAction, DocumentAction, InspectorTab, ResolvedTokens, Size, TextMeasurer, UiAction,
    ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const BRIEF: &str = "# Returns desk\n\n## Opening hours\n\nThe desk opens at **09:00** and closes at 17:30.\n\n## Refunds\n\n- Cash refunds under 20 pounds are paid at once.\n- Larger refunds go back to the card.\n\n| Item | Window |\n|---|---|\n| Tools | 30 days |\n| Plants | 7 days |\n";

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

fn artifact(kind: &str, content: &str) -> OrchArtifact {
    OrchArtifact {
        id: "brief".into(),
        task_id: "t1".into(),
        kind: kind.into(),
        title: "Returns desk brief".into(),
        content: Some(content.into()),
        version: 3,
        created_at: "2026-12-20T09:00:00Z".into(),
        ..Default::default()
    }
}

fn live(artifact: OrchArtifact) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.now_ms = 1_766_480_400_000;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![serde_json::from_value(json!({
        "id": "t1", "title": "Write the returns brief", "project_id": "p1"
    }))
    .unwrap()];
    state.artifacts = vec![artifact];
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

#[test]
fn a_document_reads_as_markdown() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    shots(&mut app, "read");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-editor", "label_contains": "Returns desk brief" }]),
    );
}

#[test]
fn a_document_that_cannot_be_loaded_says_so() {
    let mut missing = artifact("doc", "");
    missing.content = None;
    let mut app = harness(live(missing));
    shots(&mut app, "read-empty");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-no-content" }]),
    );
}

fn click(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> Option<UiAction> {
    app.click_test_id(test_id).unwrap()
}

fn document(action: DocumentAction) -> Option<UiAction> {
    Some(ArtifactsAction::Document(action).into())
}

#[test]
fn editing_marks_the_document_unsaved_and_saves_it() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    click(&mut app, "artifact-mode-source");
    shots(&mut app, "source");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-save", "label_contains": "Saved" },
            { "op": "click", "test_id": "artifact:brief" },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "# Returns desk\nClosed on Sundays." },
            { "op": "assert_node", "test_id": "artifact-save", "label_contains": "Save*" },
        ]),
    );
    click(&mut app, "artifact-mode-split");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-edit-state", "label_contains": "Unsaved" }]),
    );
    shots(&mut app, "split");
    assert_eq!(
        click(&mut app, "artifact-save"),
        Some(ArtifactsAction::Save("brief".into()).into())
    );
    assert_eq!(
        click(&mut app, "artifact-discard"),
        Some(ArtifactsAction::Discard("brief".into()).into())
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-edit-state", "label_contains": "v3" }]),
    );
}

#[test]
fn a_newer_version_asks_before_overwriting() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    app.state_mut()
        .apply_action(UiAction::from(ArtifactsAction::Edit {
            artifact_id: "brief".into(),
            text: "# Mine".into(),
        }));
    app.state_mut().artifacts[0].version = 4;
    shots(&mut app, "conflict-version");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-conflict" }]),
    );
    assert_eq!(
        click(&mut app, "artifact-overwrite"),
        document(DocumentAction::Overwrite("brief".into()))
    );
}

#[test]
fn a_file_changed_underneath_is_not_overwritten_silently() {
    let mut filed = artifact("doc", BRIEF);
    filed.path = Some("/work/desk/returns.md".into());
    let mut state = live(filed);
    state.apply_action(UiAction::from(ArtifactsAction::Edit {
        artifact_id: "brief".into(),
        text: "# Mine".into(),
    }));
    state.apply_action(UiAction::from(ArtifactsAction::Save("brief".into())));
    let read: ApiCommand = ReviewCommand::ReadFile {
        task_id: "t1".into(),
        path: "/work/desk/returns.md".into(),
    }
    .into();
    let file = TaskFileResponse {
        path: "/work/desk/returns.md".into(),
        display_path: "returns.md".into(),
        content: Some("# Edited in another editor".into()),
        truncated: false,
    };
    state.apply_response(
        &read,
        ApiResponse::Review(ReviewReply::ReadFile(Box::new(file))),
    );
    let mut app = harness(state);
    shots(&mut app, "conflict-file");
    assert_eq!(
        click(&mut app, "artifact-keep-editing"),
        document(DocumentAction::KeepEditing("brief".into()))
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-conflict" }]),
    );
}
