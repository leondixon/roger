#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    DocumentsAction, FeatureAction, FilesAction, InputEvent, InspectorAction, InspectorTab,
    MdEvent, Modifiers, NativeAction, PaintCommand, Point, PointerButton, ResolvedTokens, Size,
    TextMeasurer, UiAction, ViewMode, WebAuth, WebContent,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const SOURCE: &str =
    "// orchard\nfn main() {\n    let trees = 12;\n\n    println!(\"{trees}\");\n}\n";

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

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.tasks = vec![OrchTask {
        id: "t1".into(),
        title: "Planting".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    }];
    state.chat = Some(Chat {
        id: "c1".into(),
        ..Default::default()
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

fn click(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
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

fn native(app: &mut TestHarness<impl ViewRenderer>) -> Vec<NativeAction> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Native(action) => Some(action),
            _ => None,
        })
        .collect()
}

fn reads(effects: Vec<BackendEffect>) -> Vec<ApiCommand> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .filter(|command| {
            matches!(
                command,
                ApiCommand::Review(ReviewCommand::ReadFile { .. })
                    | ApiCommand::Chat(ChatCommand::ReadFile { .. })
            )
        })
        .collect()
}

fn thread_read(path: &str) -> ApiCommand {
    ReviewCommand::ReadFile {
        task_id: "t1".into(),
        path: path.into(),
    }
    .into()
}

fn chat_read(path: &str) -> ApiCommand {
    ChatCommand::ReadFile {
        chat_id: "c1".into(),
        path: path.into(),
    }
    .into()
}

fn open(
    app: &mut TestHarness<impl ViewRenderer>,
    task_id: Option<&str>,
    path: &str,
    lines: Option<(u32, u32)>,
) -> Vec<ApiCommand> {
    let action = InspectorAction::OpenFile {
        task_id: task_id.map(str::to_string),
        chat_id: None,
        path: path.into(),
        line: lines.map(|l| l.0),
        line_end: lines.map(|l| l.1),
    };
    let state = app.state_mut();
    let effect = state.apply_action(action.into());
    state.pending_effects.extend(effect);
    let asked = reads(state.take_effects());
    app.render_frame().unwrap();
    asked
}

fn answer(app: &mut TestHarness<impl ViewRenderer>, command: &ApiCommand, body: Value) {
    let response = command.decode(body).unwrap();
    app.state_mut().apply_response(command, response);
    app.render_frame().unwrap();
}

fn file(path: &str, kind: &str, content: Option<&str>) -> Value {
    let name = path.rsplit('/').next().unwrap();
    json!({
        "path": path,
        "resolved_path": format!("/tmp/orchard/{path}"),
        "display_path": path,
        "name": name,
        "extension": name.rsplit('.').next(),
        "mime": "application/octet-stream",
        "viewer_kind": kind,
        "content": content,
        "raw_url": format!("/api/chats/c1/files/raw?path={name}"),
        "byte_size": 2048,
        "content_hash": "0123456789abcdef0123456789abcdef",
    })
}

fn chat_file(path: &str, kind: &str, content: Option<&str>) -> TestHarness<impl ViewRenderer> {
    let mut app = harness(live());
    assert_eq!(open(&mut app, None, path, None), [chat_read(path)]);
    answer(&mut app, &chat_read(path), file(path, kind, content));
    app
}

fn surface(app: &mut TestHarness<impl ViewRenderer>) -> WebContent {
    let frame = app.render_frame().unwrap();
    let [surface] = frame.web_surfaces.as_slice() else {
        panic!("expected one page, got {:?}", frame.web_surfaces);
    };
    surface.content.clone()
}

#[test]
fn a_thread_file_loads_highlights_its_lines_and_copies() {
    let mut app = harness(live());
    let asked = open(&mut app, Some("t1"), "src/main.rs", Some((2, 3)));
    assert_eq!(asked, [thread_read("src/main.rs")]);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-loading" }]),
    );
    shots(&mut app, "file-loading");
    answer(
        &mut app,
        &thread_read("src/main.rs"),
        json!({ "path": "src/main.rs", "display_path": "src/main.rs", "content": SOURCE, "truncated": true }),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "inspector-title", "label_contains": "Planting" },
            { "op": "assert_node", "test_id": "file-path", "label_contains": "src/main.rs" },
            { "op": "assert_node", "test_id": "file-truncated", "label_contains": "Preview truncated" },
            { "op": "assert_node", "test_id": "file-line-1", "selected": false },
            { "op": "assert_node", "test_id": "file-line-2", "selected": true },
            { "op": "assert_node", "test_id": "file-line-3", "selected": true },
            { "op": "assert_node", "test_id": "file-line-4", "selected": false }
        ]),
    );
    shots(&mut app, "file-source");
    app.take_effects();
    click(&mut app, "file-copy");
    assert_eq!(native(&mut app), [NativeAction::CopyText(SOURCE.into())]);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-copy", "label_contains": "Copy file" }]),
    );
    click(&mut app, "inspector-close");
    assert!(app.state().features.inspector.open_file.is_none());
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "thread-inspector" }]),
    );
}

#[test]
fn file_lines_can_be_selected_and_copied() {
    let mut app = harness(live());
    open(&mut app, Some("t1"), "src/main.rs", None);
    answer(
        &mut app,
        &thread_read("src/main.rs"),
        json!({ "path": "src/main.rs", "display_path": "src/main.rs", "content": SOURCE, "truncated": false }),
    );
    run(
        &mut app,
        json!([
            { "op": "drag", "from": "file-line-1", "to": "file-line-3" },
            { "op": "press_key", "key": "cmd+c" }
        ]),
    );
    let copied = app.clipboard_mut().text.clone().unwrap_or_default();
    assert!(
        copied.contains("fn main() {\n    let trees = 12;"),
        "{copied:?}"
    );
}

#[test]
fn choosing_a_tab_leaves_the_file() {
    let mut app = harness(live());
    open(&mut app, Some("t1"), "notes.txt", None);
    click(&mut app, "inspector-tab-activity");
    assert!(app.state().features.inspector.open_file.is_none());
    assert_eq!(app.state().inspector_tab, InspectorTab::Activity);
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "file-view" }]),
    );
}

#[test]
fn a_file_that_cannot_be_read_offers_retry() {
    let mut app = harness(live());
    open(&mut app, Some("t1"), "gone.txt", None);
    app.state_mut().apply_failure(
        &thread_read("gone.txt"),
        &roger_state::ApiError::local("no such file"),
    );
    assert_eq!(app.state().status_toast, None);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-error", "value_contains": "no such file" }]),
    );
    shots(&mut app, "file-error");
    app.take_effects();
    click(&mut app, "file-retry");
    assert_eq!(reads(app.take_effects()), [thread_read("gone.txt")]);
}

#[test]
fn a_binary_thread_file_says_it_cannot_be_previewed() {
    let mut app = harness(live());
    open(&mut app, Some("t1"), "data.bin", None);
    answer(
        &mut app,
        &thread_read("data.bin"),
        json!({ "path": "data.bin", "display_path": "data.bin", "content": null, "truncated": false }),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-error", "value_contains": "can’t be previewed" }]),
    );
}

#[test]
fn a_thread_picture_is_shown_from_the_thread_and_opens_fullscreen() {
    let mut app = harness(live());
    assert!(open(&mut app, Some("t1"), "shots/row.png", None).is_empty());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-image", "label_contains": "row.png" }]),
    );
    click(&mut app, "file-fullscreen");
    let lightbox = app.state().features.shell.lightbox.as_ref();
    assert!(lightbox.is_some());
}

#[test]
fn thread_markdown_is_rendered() {
    let mut app = harness(live());
    open(&mut app, Some("t1"), "docs/plan.md", None);
    answer(
        &mut app,
        &thread_read("docs/plan.md"),
        json!({ "path": "docs/plan.md", "display_path": "docs/plan.md", "content": "# Spring plan\n\n![rows](img/rows.png)\n\n- prune\n- graft\n", "truncated": false }),
    );
    let frame = app.render_frame().unwrap();
    let pictures: Vec<&str> = frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::Image { source, .. } => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        pictures,
        ["/api/orchestrator/tasks/t1/image?path=docs%2Fimg%2Frows.png"]
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "file-line-1" }]),
    );
    shots(&mut app, "file-markdown");
}

#[test]
fn a_published_file_opens_the_artifact_instead() {
    let mut state = live();
    state.artifacts = vec![OrchArtifact {
        id: "a1".into(),
        task_id: "t1".into(),
        kind: "doc".into(),
        title: "Plan".into(),
        path: Some("docs/plan.md".into()),
        content: Some("# Plan".into()),
        ..Default::default()
    }];
    let mut app = harness(state);
    open(&mut app, Some("t1"), "/tmp/orchard/docs/plan.md", None);
    assert!(app.state().features.inspector.open_file.is_none());
    assert_eq!(app.state().features.artifacts.open.as_deref(), Some("a1"));
    assert_eq!(app.state().inspector_tab, InspectorTab::Artifacts);
}

#[test]
fn a_table_is_filtered_and_sorted() {
    let csv = "tree,age\nplum,12\napple,3\npear,101\n";
    let mut app = chat_file("trees.csv", "csv", Some(csv));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-csv-count", "label_contains": "3 rows · 2 cols" }]),
    );
    shots(&mut app, "file-csv");
    click(&mut app, "file-csv-sort-1");
    assert_eq!(app.state().features.files.shown_rows, [1, 0, 2]);
    click(&mut app, "file-csv-sort-1");
    assert_eq!(app.state().features.files.shown_rows, [2, 0, 1]);
    click(&mut app, "file-csv-reset");
    assert_eq!(app.state().features.files.shown_rows, [0, 1, 2]);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "file-csv-filter" },
            { "op": "type_text", "text": "PL" },
            { "op": "assert_node", "test_id": "file-csv-count", "label_contains": "2 of 3 rows" },
            { "op": "type_text", "text": "zz" },
            { "op": "assert_node", "test_id": "file-csv-no-match", "label_contains": "No rows match" }
        ]),
    );
    shots(&mut app, "file-csv-no-match");
}

#[test]
fn json_is_formatted_and_copied() {
    let mut app = chat_file("plot.json", "json", Some("{\"rows\":4,\"trees\":[1,2]}"));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-json-summary" }]),
    );
    shots(&mut app, "file-json");
    app.take_effects();
    click(&mut app, "file-copy-formatted");
    let Some(NativeAction::CopyText(copied)) = native(&mut app).pop() else {
        panic!("nothing was copied");
    };
    assert!(copied.contains("\n  \"rows\": 4"), "{copied}");
}

#[test]
fn json_lines_are_copied_one_record_at_a_time() {
    let lines = "{\"tree\":\"plum\"}\n{\"tree\":\n{\"tree\":\"pear\"}\n";
    let mut app = chat_file("log.jsonl", "json", Some(lines));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "file-record-1" },
            { "op": "assert_node", "test_id": "file-record-3" }
        ]),
    );
    shots(&mut app, "file-jsonl");
    app.take_effects();
    click(&mut app, "file-record-copy-3");
    let Some(NativeAction::CopyText(copied)) = native(&mut app).pop() else {
        panic!("nothing was copied");
    };
    assert!(copied.contains("pear"), "{copied}");
}

#[test]
fn an_unknown_file_can_be_opened_shown_or_downloaded() {
    let mut app = chat_file("seeds.zip", "binary", None);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-binary", "value_contains": "inline preview isn't available" }]),
    );
    shots(&mut app, "file-binary");
    app.take_effects();
    click(&mut app, "file-open");
    click(&mut app, "file-reveal");
    click(&mut app, "file-download");
    assert_eq!(
        native(&mut app),
        [
            NativeAction::OpenPath("/tmp/orchard/seeds.zip".into()),
            NativeAction::RevealInFinder("/tmp/orchard/seeds.zip".into()),
            NativeAction::SaveAttachment {
                url: "/api/chats/c1/files/raw?path=seeds.zip&download=1".into(),
                filename: Some("seeds.zip".into()),
            },
        ]
    );
}

#[test]
fn a_page_runs_isolated_from_the_backend() {
    let html = "<h1>Orchard</h1><script>fetch('/api/settings')</script>";
    let mut app = chat_file("map.html", "html", Some(html));
    assert_eq!(surface(&mut app), WebContent::Html { html: html.into() });
    shots(&mut app, "file-html");
    let before = app.render_frame().unwrap().web_surfaces[0].id.clone();
    click(&mut app, "file-reload");
    assert_ne!(app.render_frame().unwrap().web_surfaces[0].id, before);
}

#[test]
fn a_pdf_is_loaded_from_the_backend() {
    let mut app = chat_file("guide.pdf", "pdf", None);
    let url = format!("{DEFAULT_BACKEND_URL}/api/chats/c1/files/raw?path=guide.pdf");
    assert_eq!(
        surface(&mut app),
        WebContent::Url {
            url,
            auth: WebAuth::Backend
        }
    );
}

#[test]
fn sound_and_film_play_from_the_backend() {
    for (path, kind) in [("birds.mp3", "audio"), ("prune.mp4", "video")] {
        let mut app = chat_file(path, kind, None);
        let url = format!("{DEFAULT_BACKEND_URL}/api/chats/c1/files/raw?path={path}");
        assert_eq!(
            surface(&mut app),
            WebContent::Media {
                url,
                title: path.into(),
                auth: WebAuth::Backend
            }
        );
        shots(&mut app, &format!("file-{kind}"));
    }
}

#[test]
fn a_picture_of_rogers_has_its_controls() {
    let mut app = chat_file("plot.png", "image", None);
    app.take_effects();
    click(&mut app, "file-copy-image");
    assert_eq!(
        native(&mut app),
        [NativeAction::CopyImage {
            url: "/api/chats/c1/files/raw?path=plot.png".into()
        }]
    );
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "file-backdrop-light" },
            { "op": "assert_node", "test_id": "file-backdrop-light", "selected": true }
        ]),
    );
}

#[test]
fn a_file_link_in_rogers_answer_waits_for_the_conversation() {
    let mut state = live();
    state.chat = None;
    let mut app = harness(state);
    assert!(open(&mut app, None, "notes.txt", None).is_empty());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-error", "value_contains": "isn’t ready" }]),
    );
}

#[test]
fn an_image_is_zoomed_dragged_and_sized() {
    let mut app = harness(live());
    assert!(open(&mut app, Some("t1"), "shots/row.png", None).is_empty());
    let source = app.state().shown_image_source().unwrap();
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "file-dimensions" },
            { "op": "assert_node", "test_id": "file-zoom-level", "label_contains": "Fit" }
        ]),
    );
    app.state_mut().apply_action(
        FilesAction::ImageMeasured {
            source,
            natural: Size::new(2000.0, 1200.0),
        }
        .into(),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "file-dimensions", "label_contains": "2000 × 1200" },
            { "op": "click", "test_id": "file-zoom-actual" },
            { "op": "click", "test_id": "file-zoom-in" },
            { "op": "assert_node", "test_id": "file-zoom-level", "label_contains": "125%" }
        ]),
    );
    let frame = app.render_frame().unwrap();
    let image = frame.ui_tree.find_by_test_id("file-image").unwrap().bounds;
    assert_eq!((image.width, image.height), (2500.0, 1500.0));
    let stage = frame.interaction.scroll("file-stage").unwrap().bounds;
    let from = Point::new(stage.x + 300.0, stage.y + 300.0);
    let to = Point::new(from.x - 90.0, from.y - 70.0);
    app.send(InputEvent::PointerMove(from)).unwrap();
    app.send(InputEvent::PointerDown {
        point: from,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    })
    .unwrap();
    app.send(InputEvent::PointerMove(to)).unwrap();
    app.send(InputEvent::PointerUp {
        point: to,
        button: PointerButton::Primary,
    })
    .unwrap();
    let frame = app.render_frame().unwrap();
    let offset = frame.interaction.scroll("file-stage").unwrap().offset;
    assert_eq!(offset, Point::new(90.0, 70.0));
    shots(&mut app, "image-zoomed");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "file-zoom-fit" },
            { "op": "assert_node", "test_id": "file-zoom-level", "label_contains": "Fit" }
        ]),
    );
}

#[test]
fn thread_json_files_and_artifacts_switch_between_formatted_and_source() {
    let mut app = harness(live());
    let effects = open(&mut app, Some("t1"), "data/config.jsonc", None);
    let command = effects.into_iter().next().expect("expected read command");
    app.state_mut().apply_response(
        &command,
        roger_protocol::ApiResponse::Review(roger_protocol::ReviewReply::ReadFile(Box::new(
            roger_protocol::TaskFileResponse {
                path: "data/config.jsonc".into(),
                display_path: "data/config.jsonc".into(),
                content: Some("{ // comment\n  \"enabled\": true,\n  \"count\": 3,\n}".into()),
                ..Default::default()
            },
        ))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "file-mode-formatted", "selected": true },
            { "op": "assert_node", "test_id": "file-json-summary", "label_contains": "Object · 2 keys" }
        ]),
    );
    shots(&mut app, "thread-json");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "file-mode-source" },
            { "op": "assert_node", "test_id": "file-mode-source", "selected": true },
            { "op": "assert_absent", "test_id": "file-json-summary" },
            { "op": "click", "test_id": "file-mode-formatted" },
            { "op": "assert_node", "test_id": "file-json-summary" }
        ]),
    );
    app.take_effects();
    click(&mut app, "file-copy-formatted");
    let Some(NativeAction::CopyText(copied)) = native(&mut app).pop() else {
        panic!("expected formatted JSON copy");
    };
    assert!(copied.contains("\"enabled\": true"), "{copied}");

    let mut state = live();
    state.artifacts = vec![
        OrchArtifact {
            id: "a_json".into(),
            task_id: "t1".into(),
            kind: "doc".into(),
            title: "response.json".into(),
            content: Some("{\"ok\":true,\"items\":[1,2]}".into()),
            ..Default::default()
        },
        OrchArtifact {
            id: "a_bad".into(),
            task_id: "t1".into(),
            kind: "doc".into(),
            title: "broken.json".into(),
            content: Some("{broken".into()),
            ..Default::default()
        },
    ];
    let mut app = harness(state);
    app.state_mut()
        .apply_action(InspectorAction::ShowArtifact("a_json".into()).into());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-mode-read", "selected": true },
            { "op": "assert_node", "test_id": "artifact-json-summary", "label_contains": "Object · 2 keys" },
            { "op": "click", "test_id": "artifact-mode-source" },
            { "op": "assert_node", "test_id": "artifact-mode-source", "selected": true },
            { "op": "assert_absent", "test_id": "artifact-json-summary" },
            { "op": "click", "test_id": "artifact-mode-read" },
            { "op": "assert_node", "test_id": "artifact-json-summary" }
        ]),
    );
    app.take_effects();
    click(&mut app, "artifact-copy-formatted");
    let Some(NativeAction::CopyText(copied)) = native(&mut app).pop() else {
        panic!("expected formatted artifact JSON copy");
    };
    assert!(copied.contains("\n  \"ok\": true"), "{copied}");

    app.state_mut()
        .apply_action(InspectorAction::ShowArtifact("a_bad".into()).into());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-mode-source", "selected": true },
            { "op": "assert_absent", "test_id": "artifact-json-summary" },
            { "op": "click", "test_id": "artifact-mode-read" },
            { "op": "assert_node", "test_id": "artifact-json-error" }
        ]),
    );
}

#[test]
fn image_artifact_has_shared_toolbar_works_beside_compare_and_stays_above_followup() {
    let mut state = live();
    state.artifacts = vec![
        OrchArtifact {
            id: "img_v1".into(),
            task_id: "t1".into(),
            kind: "image".into(),
            title: "Layout screenshot".into(),
            path: Some("shots/layout.png".into()),
            version: 1,
            created_at: "2026-12-27T01:00:00Z".into(),
            ..Default::default()
        },
        OrchArtifact {
            id: "img_v2".into(),
            task_id: "t1".into(),
            kind: "image".into(),
            title: "Layout screenshot".into(),
            path: Some("shots/layout.png".into()),
            version: 2,
            created_at: "2026-12-27T02:00:00Z".into(),
            ..Default::default()
        },
    ];
    let mut app = harness(state);
    app.state_mut()
        .apply_action(InspectorAction::ShowArtifact("img_v2".into()).into());
    let source = app.state().shown_image_source().unwrap();
    app.state_mut().apply_action(
        FilesAction::ImageMeasured {
            source,
            natural: Size::new(2000.0, 1400.0),
        }
        .into(),
    );

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-version-tabs" },
            { "op": "assert_node", "test_id": "image-compare-toggle" },
            { "op": "assert_node", "test_id": "artifact-zoom-level", "label_contains": "Fit" },
            { "op": "assert_node", "test_id": "artifact-zoom-fit", "selected": true },
            { "op": "assert_node", "test_id": "artifact-dimensions", "label_contains": "2000 × 1400" },
            { "op": "click", "test_id": "artifact-backdrop-dark" },
            { "op": "assert_node", "test_id": "artifact-backdrop-dark", "selected": true },
            { "op": "click", "test_id": "artifact-backdrop-light" },
            { "op": "assert_node", "test_id": "artifact-backdrop-light", "selected": true }
        ]),
    );

    for size in [Size::new(1440.0, 900.0), Size::new(1100.0, 760.0)] {
        app.set_viewport(size);
        let fit_frame = app.render_frame().unwrap();
        let stage = fit_frame
            .ui_tree
            .find_by_test_id("artifact-stage")
            .unwrap()
            .bounds;
        let image = fit_frame
            .ui_tree
            .find_by_test_id("artifact-image")
            .unwrap()
            .bounds;
        let followup = fit_frame.ui_tree.find_by_test_id("files:t1").unwrap().bounds;
        assert!(
            stage.y + stage.height <= followup.y + 0.5,
            "stage overlapped follow-up at {size:?}: stage={stage:?}, followup={followup:?}"
        );
        assert!(
            image.y + image.height <= followup.y + 0.5,
            "fit image pushed under follow-up at {size:?}: image={image:?}, followup={followup:?}"
        );
        assert!(
            followup.y + followup.height <= size.height + 0.5,
            "follow-up pushed out of viewport at {size:?}: followup={followup:?}"
        );

        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "artifact-zoom-actual" },
                { "op": "assert_node", "test_id": "artifact-zoom-level", "label_contains": "100%" },
                { "op": "click", "test_id": "artifact-zoom-in" },
                { "op": "assert_node", "test_id": "artifact-zoom-level", "label_contains": "125%" },
                { "op": "click", "test_id": "artifact-zoom-out" },
                { "op": "assert_node", "test_id": "artifact-zoom-level", "label_contains": "100%" }
            ]),
        );
        let zoomed_frame = app.render_frame().unwrap();
        let zoomed_stage = zoomed_frame
            .interaction
            .scroll("artifact-stage")
            .unwrap()
            .bounds;
        let zoomed_followup = zoomed_frame
            .ui_tree
            .find_by_test_id("files:t1")
            .unwrap()
            .bounds;
        assert!(
            zoomed_stage.y + zoomed_stage.height <= zoomed_followup.y + 0.5,
            "zoomed stage overlapped follow-up at {size:?}: stage={zoomed_stage:?}, followup={zoomed_followup:?}"
        );
        assert!(
            zoomed_followup.y + zoomed_followup.height <= size.height + 0.5,
            "follow-up pushed out of viewport when zoomed at {size:?}: followup={zoomed_followup:?}"
        );
        click(&mut app, "artifact-zoom-fit");
    }

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "image-compare-toggle" },
            { "op": "assert_node", "test_id": "artifact-compare" },
            { "op": "click", "test_id": "compare-close" },
            { "op": "assert_absent", "test_id": "artifact-compare" },
            { "op": "assert_node", "test_id": "artifact-zoom-fit", "selected": true },
            { "op": "assert_node", "test_id": "artifact-dimensions", "label_contains": "2000 × 1400" }
        ]),
    );
}

#[test]
fn a_file_link_in_a_standalone_chat_reads_with_its_own_chat_id_and_retries() {
    let path = "/tmp/orchard/report.json";
    let mut state = live();
    state.apply_action(UiAction::SetCanvasMode(roger_core::CanvasMode::Cards));
    state.standalone_chats = vec![serde_json::from_value(json!({
        "id": "schat_42",
        "title": "Report check",
        "status": "open",
        "messages": [
            {
                "id": "sm1",
                "role": "assistant",
                "content": format!("See [report.json](file://{path}) for details.")
            }
        ]
    }))
    .unwrap()];
    state.active_standalone_chat_id = Some("schat_42".into());
    state.features.chats.standalone_open = true;

    let mut app = harness(state);
    let frame = app.render_frame().unwrap();
    let link_bounds = frame
        .hit_regions
        .iter()
        .find_map(|region| match region.action.as_ref() {
            Some(UiAction::Feature(feature)) => match feature.as_ref() {
                FeatureAction::Documents(DocumentsAction::Event {
                    event: MdEvent::OpenFile { path: target, .. },
                    ..
                }) if target == path => Some(region.bounds),
                _ => None,
            },
            _ => None,
        })
        .expect("file link hit region in standalone chat");

    let expected: ApiCommand = ChatCommand::ReadFile {
        chat_id: "schat_42".into(),
        path: path.into(),
    }
    .into();

    app.take_effects();
    let center = Point::new(
        link_bounds.x + link_bounds.width * 0.5,
        link_bounds.y + link_bounds.height * 0.5,
    );
    app.click_point(center).unwrap();
    assert_eq!(reads(app.take_effects()), std::slice::from_ref(&expected));

    app.state_mut().apply_failure(
        &expected,
        &roger_state::ApiError::local("temporary read error"),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "file-error", "value_contains": "temporary read error" }]),
    );

    app.take_effects();
    click(&mut app, "file-retry");
    assert_eq!(reads(app.take_effects()), std::slice::from_ref(&expected));

    answer(
        &mut app,
        &expected,
        json!({
            "path": path,
            "resolved_path": path,
            "display_path": "report.json",
            "name": "report.json",
            "extension": "json",
            "mime": "application/json",
            "viewer_kind": "json",
            "content": "{\"ok\":true,\"count\":7}",
            "raw_url": "/api/chats/schat_42/files/raw?path=%2Ftmp%2Forchard%2Freport.json",
            "byte_size": 21,
            "content_hash": "0123456789abcdef0123456789abcdef",
        }),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "file-path", "label_contains": "report.json" },
            { "op": "assert_node", "test_id": "file-json-summary", "label_contains": "Object · 2 keys" }
        ]),
    );
}
