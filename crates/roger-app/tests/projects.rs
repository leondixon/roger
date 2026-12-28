#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{ResolvedTokens, Role, Size, TextMeasurer, ViewMode};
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

fn orchard() -> Project {
    Project {
        id: "p1".into(),
        name: "Orchard".into(),
        path: "/repos/orchard".into(),
        ticket_prefix: "ORC".into(),
        color: "#14c370".into(),
        run_commands: vec![RunCommandSpec {
            id: "web".into(),
            label: "Web".into(),
            command: "make web".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![orchard()];
    state.chat = Some(Chat {
        id: "chat_main".into(),
        ..Default::default()
    });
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
fn a_repository_is_added_from_the_launcher() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-add-project" },
            { "op": "assert_node", "test_id": "project-card", "label_contains": "Add workspace" },
            { "op": "assert_absent", "test_id": "project-remove" },
        ]),
    );
    shots(&mut app, "project-add-empty");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "project:name" },
            { "op": "type_text", "text": "Harbour" },
            { "op": "assert_node", "test_id": "project-prefix-note", "label_contains": "Example ticket: " },
            { "op": "click", "test_id": "project-add-command" },
            { "op": "assert_focus", "test_id": "project:run:1:command" },
            { "op": "type_text", "text": "make run" },
            { "op": "click", "test_id": "project-color-teal" },
            { "op": "assert_node", "test_id": "project-color-teal", "checked": true },
            { "op": "click", "test_id": "project-save" },
            { "op": "assert_node", "test_id": "project-save", "label_contains": "Saving…" },
        ]),
    );
    shots(&mut app, "project-add-saving");
    let command = ApiCommand::from(ProjectCommand::Create {
        body: CreateProjectReq::default(),
    });
    let created = Project {
        id: "p2".into(),
        name: "Harbour".into(),
        ..Default::default()
    };
    app.state_mut().apply_response(
        &command,
        ApiResponse::Project(ProjectReply::Create(Box::new(created))),
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "project-card" }]),
    );
    assert_eq!(
        app.state().status_toast.as_deref(),
        Some("Added workspace \"Harbour\"")
    );
    assert_eq!(app.state().selected_project.as_deref(), Some("p2"));
}

#[test]
fn unsaved_changes_are_asked_about_before_the_dialog_closes() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-edit-p1" },
            { "op": "assert_node", "test_id": "project-card", "label_contains": "Edit workspace" },
        ]),
    );
    shots(&mut app, "project-edit");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "project:description" },
            { "op": "type_text", "text": "Fruit stall" },
            { "op": "press_key", "key": "escape" },
            { "op": "assert_node", "test_id": "project-modal:discard" },
            { "op": "click", "test_id": "project-modal:discard-keep" },
            { "op": "assert_node", "test_id": "project-save" },
            { "op": "click", "test_id": "project-cancel" },
            { "op": "click", "test_id": "project-modal:discard-confirm" },
            { "op": "assert_absent", "test_id": "project-card" },
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-edit-p1" },
            { "op": "assert_node", "test_id": "project-save" },
            { "op": "assert_absent", "test_id": "project-modal:discard" },
            { "op": "press_key", "key": "escape" },
            { "op": "assert_absent", "test_id": "project-card" },
        ]),
    );
}

#[test]
fn removing_a_repository_says_what_goes_and_asks_first() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-edit-p1" },
            { "op": "click", "test_id": "project-remove" },
            {
                "op": "assert_node",
                "test_id": "project-remove-question",
                "label_contains": "Removes “Orchard” from Roger. Files on disk are not touched."
            },
        ]),
    );
    assert!(!app.state().is_removing_project());
    let frame = app.render_frame().unwrap();
    let question = frame
        .ui_tree
        .find_by_test_id("project-remove-question")
        .unwrap();
    assert_eq!(question.role, Role::Status);
    assert!(
        !frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.role == Role::Alert),
        "repository removal confirmation must not render as an alert"
    );
    shots(&mut app, "project-remove");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "escape" },
            { "op": "assert_node", "test_id": "project-remove" },
            { "op": "click", "test_id": "project-remove" },
            { "op": "click", "test_id": "project-remove-confirm" },
            { "op": "assert_node", "test_id": "project-remove-confirm", "label_contains": "Removing…" },
            { "op": "press_key", "key": "escape" },
            { "op": "assert_node", "test_id": "project-card" },
        ]),
    );
    assert!(app.state().is_removing_project());
}

fn orchard_index(source: &str, files: usize) -> ProjectRepoIndex {
    ProjectRepoIndex {
        project_id: "p1".into(),
        repo_name: "orchard".into(),
        structural_hash: "a1b2c3".into(),
        source: source.into(),
        total_files: files,
        ..Default::default()
    }
}

fn asked(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ApiCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .collect()
}

#[test]
fn an_indexed_repository_is_reindexed_or_refined_from_the_orbit() {
    let mut state = live();
    state.repo_indexes = vec![orchard_index("heuristic", 40)];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "orbit-repos-btn" },
            { "op": "assert_node", "test_id": "indexed-repo-0", "value_contains": "0 domains · 40 files" }
        ]),
    );
    shots(&mut app, "index-list");
    app.take_effects();

    let refine = ApiCommand::from(ProjectCommand::Refine {
        project_id: "p1".into(),
    });
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "indexed-refine-p1" },
            { "op": "assert_node", "test_id": "indexed-repo-0", "value_contains": "Refining with AI…" }
        ]),
    );
    assert_eq!(asked(&mut app), std::slice::from_ref(&refine));
    shots(&mut app, "index-list-refining");
    app.state_mut().apply_response(
        &refine,
        ApiResponse::Project(ProjectReply::Refine(Box::new(orchard_index(
            "ai_refined",
            41,
        )))),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "indexed-repo-0", "value_contains": "41 files" }]),
    );

    click_and_expect(
        &mut app,
        "indexed-reindex-p1",
        ProjectCommand::Reindex {
            project_id: "p1".into(),
        }
        .into(),
    );
    click_and_expect(
        &mut app,
        "indexed-reindex-all",
        ProjectCommand::ReindexAll {}.into(),
    );
}

fn click_and_expect(app: &mut TestHarness<impl ViewRenderer>, test_id: &str, command: ApiCommand) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
    assert_eq!(asked(app), [command]);
}

#[test]
fn closing_the_project_dialog_does_not_flag_its_own_ticket_prefix_as_used() {
    let mut app = harness(live());
    app.allow_motion();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-edit-p1" },
            { "op": "assert_node", "test_id": "project-card" },
            { "op": "wait", "seconds": 0.25 },
            { "op": "assert_node", "test_id": "project-prefix-note", "label_contains": "Example ticket: ORC-42" },
            { "op": "click", "test_id": "project-save" },
        ]),
    );
    let update = ApiCommand::from(ProjectCommand::Update {
        project_id: "p1".into(),
        body: UpdateProjectReq::default(),
    });
    app.state_mut().apply_response(
        &update,
        ApiResponse::Project(ProjectReply::Update(Box::new(orchard()))),
    );
    app.render_frame().unwrap();
    run(&mut app, json!([{ "op": "wait", "seconds": 0.03 }]));
    let frame = app.render_frame().unwrap();
    let note = frame.ui_tree.find_by_test_id("project-prefix-note").unwrap();
    assert_eq!(note.label, "Example ticket: ORC-42");
    assert_eq!(note.role, Role::Region);
    assert!(
        !frame
            .ui_tree
            .find_by_test_id("project-save")
            .unwrap()
            .disabled,
        "save button must not flash disabled while closing"
    );
    assert!(
        !frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.role == Role::Alert),
        "closing the project dialog must not render an alert"
    );
    run(
        &mut app,
        json!([
            { "op": "wait", "seconds": 0.2 },
            { "op": "assert_absent", "test_id": "project-card" },
        ]),
    );

    let mut cancel_app = harness(live());
    cancel_app.allow_motion();
    run(
        &mut cancel_app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-edit-p1" },
            { "op": "assert_node", "test_id": "project-card" },
            { "op": "wait", "seconds": 0.25 },
            { "op": "assert_node", "test_id": "project-card" },
            { "op": "press_key", "key": "escape" },
            { "op": "assert_node", "test_id": "project-card" },
            { "op": "wait", "seconds": 0.03 },
        ]),
    );
    let cancel_frame = cancel_app.render_frame().unwrap();
    let cancel_note = cancel_frame
        .ui_tree
        .find_by_test_id("project-prefix-note")
        .unwrap();
    assert_eq!(cancel_note.label, "Example ticket: ORC-42");
    assert_eq!(cancel_note.role, Role::Region);

    let mut create_app = harness(live());
    create_app.allow_motion();
    run(
        &mut create_app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-add-project" },
            { "op": "assert_node", "test_id": "project-card" },
            { "op": "wait", "seconds": 0.25 },
            { "op": "click", "test_id": "project:name" },
            { "op": "type_text", "text": "Harbour" },
            { "op": "assert_node", "test_id": "project-prefix-note", "label_contains": "Example ticket: " },
            { "op": "click", "test_id": "project-save" },
        ]),
    );
    let create = ApiCommand::from(ProjectCommand::Create {
        body: CreateProjectReq::default(),
    });
    let created = Project {
        id: "p2".into(),
        name: "Harbour".into(),
        ticket_prefix: create_app
            .state()
            .features
            .shell
            .project_form
            .values
            .ticket_prefix
            .clone(),
        ..Default::default()
    };
    let expected = format!("Example ticket: {}-42", created.ticket_prefix);
    create_app.state_mut().apply_response(
        &create,
        ApiResponse::Project(ProjectReply::Create(Box::new(created))),
    );
    create_app.render_frame().unwrap();
    run(&mut create_app, json!([{ "op": "wait", "seconds": 0.03 }]));
    let create_frame = create_app.render_frame().unwrap();
    let create_note = create_frame
        .ui_tree
        .find_by_test_id("project-prefix-note")
        .unwrap();
    assert_eq!(create_note.label, expected);
    assert!(
        !create_frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.role == Role::Alert),
        "closing after creating a project must not render an alert"
    );
    run(
        &mut create_app,
        json!([
            { "op": "wait", "seconds": 0.2 },
            { "op": "assert_absent", "test_id": "project-card" },
        ]),
    );
}

#[test]
fn duplicate_ticket_prefix_validation_uses_status_role_not_alert() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "repo-chip" },
            { "op": "click", "test_id": "repo-add-project" },
            { "op": "click", "test_id": "project:prefix" },
            { "op": "type_text", "text": "ORC" },
            {
                "op": "assert_node",
                "test_id": "project-prefix-note",
                "label_contains": "Already used by Orchard."
            },
        ]),
    );
    let frame = app.render_frame().unwrap();
    let note = frame.ui_tree.find_by_test_id("project-prefix-note").unwrap();
    assert_eq!(note.role, Role::Status);
    assert!(
        !frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.role == Role::Alert),
        "inline ticket prefix validation must not render as an alert"
    );
}
