#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    InputEvent, InspectorTab, Modifiers, Point, PointerButton, ResolvedTokens, Size, TextMeasurer,
    UiAction, ViewMode,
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

fn index() -> ProjectRepoIndex {
    let domain = |id: &str, label: &str, layer: &str, glob: &str| {
        json!({
            "id": id, "label": label, "layer": layer, "globs": [glob],
            "summary": format!("{label} of the orchard."), "file_count": 14,
            "personal_commits_30d": 3, "total_commits_30d": 9
        })
    };
    let mut beds = domain("beds", "Beds", "ui", "web/**");
    beds["submodules"] =
        json!([{ "id": "beds-map", "label": "Map", "path": "web/map", "file_count": 4 }]);
    serde_json::from_value(json!({
        "project_id": "p1",
        "repo_name": "orchard",
        "structural_hash": "1",
        "domains": [
            beds,
            domain("soil", "Soil", "data", "db/**"),
            domain("water", "Water", "core", "water/**"),
            domain("harvest", "Harvest", "api", "api/**"),
        ],
        "edges": [{ "from": "beds", "to": "soil" }, { "from": "harvest", "to": "water" }]
    }))
    .unwrap()
}

fn changes() -> Value {
    json!({
        "available": true,
        "branch": "spring/pruning",
        "files": [
            { "path": "web/map/rows.ts", "status": "M", "additions": 40, "deletions": 6 },
            { "path": "web/map/legend.ts", "status": "A", "additions": 12, "deletions": 0 },
            { "path": "db/old.sql", "status": "D", "additions": 0, "deletions": 30 },
            { "path": "README.md", "status": "M", "additions": 2, "deletions": 1 }
        ]
    })
}

fn live(indexed: bool) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.tasks = vec![OrchTask {
        id: "t1".into(),
        title: "Pruning".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    }];
    if indexed {
        state.repo_indexes = vec![index()];
    }
    state
}

fn opened(indexed: bool) -> TestHarness<impl ViewRenderer> {
    let mut state = live(indexed);
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Impact,
    });
    let asked = state.take_effects();
    assert!(
        asked.contains(&BackendEffect::Api(Box::new(diff()))),
        "{asked:?}"
    );
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn diff() -> ApiCommand {
    ReviewCommand::Diff {
        task_id: "t1".into(),
    }
    .into()
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn click(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
}

fn answer(app: &mut TestHarness<impl ViewRenderer>, body: Value) {
    let response = diff().decode(body).unwrap();
    app.state_mut().apply_response(&diff(), response);
    app.render_frame().unwrap();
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
fn the_diff_is_mapped_onto_the_repo() {
    let mut app = opened(true);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "impact-loading" }]),
    );
    shots(&mut app, "impact-loading");
    answer(&mut app, changes());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "impact-summary", "label_contains": "2 of 4 domains · 4 files +54 -37" },
            { "op": "assert_node", "test_id": "impact-domain-beds", "label_contains": "Beds domain, Modified: 2 changed files, +52 additions, -6 deletions" },
            { "op": "assert_node", "test_id": "impact-domain-soil", "label_contains": "Soil domain, Deleted: 1 changed file" },
            { "op": "assert_node", "test_id": "impact-domain-water", "label_contains": "Water domain, 14 files" },
            { "op": "assert_node", "test_id": "impact-unmapped", "label_contains": "+1 other" },
            { "op": "assert_absent", "test_id": "impact-domain-inspector" }
        ]),
    );
    shots(&mut app, "impact-map");
}

#[test]
fn a_domain_shows_its_changes_and_leads_to_the_diff() {
    let mut app = opened(true);
    answer(&mut app, changes());
    click(&mut app, "impact-domain-beds");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "impact-domain-inspector", "label_contains": "Beds domain inspector" },
            { "op": "assert_node", "test_id": "impact-file-web/map/rows.ts", "label_contains": "Jump to web/map/rows.ts in Diff" },
            { "op": "assert_node", "test_id": "impact-sub-beds-map" },
            { "op": "assert_node", "test_id": "impact-connected-soil" }
        ]),
    );
    shots(&mut app, "impact-domain");
    click(&mut app, "impact-sub-beds-map");
    assert_eq!(
        app.state().features.impact.submodule.as_deref(),
        Some("beds-map")
    );
    click(&mut app, "impact-show-all");
    assert_eq!(app.state().features.impact.submodule, None);
    click(&mut app, "impact-connected-soil");
    assert_eq!(
        app.state().features.impact.selected.as_deref(),
        Some("soil")
    );
    click(&mut app, "impact-close");
    assert_eq!(app.state().features.impact.selected, None);
    click(&mut app, "impact-domain-water");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "impact-untouched" }]),
    );
    click(&mut app, "impact-domain-soil");
    click(&mut app, "impact-file-db/old.sql");
    assert_eq!(app.state().inspector_tab, InspectorTab::Diff);
}

#[test]
fn a_domain_filters_the_diff_until_the_filter_is_cleared() {
    let mut app = opened(true);
    answer(&mut app, changes());
    click(&mut app, "impact-domain-beds");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "impact-filter-diff", "label_contains": "Filter Diff to Beds (2)" }]),
    );
    shots(&mut app, "impact-filter");
    click(&mut app, "impact-filter-diff");
    assert_eq!(app.state().inspector_tab, InspectorTab::Diff);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "diff-filter-bar", "label_contains": "Filtered to Beds · 2 of 4 files" },
            { "op": "assert_node", "test_id": "diff-file-0" },
            { "op": "assert_node", "test_id": "diff-file-1" },
            { "op": "assert_absent", "test_id": "diff-file-2" }
        ]),
    );
    shots(&mut app, "impact-filtered-diff");
    click(&mut app, "diff-filter-clear");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "diff-filter-bar" }]),
    );

    click(&mut app, "inspector-tab-impact");
    click(&mut app, "impact-unmapped");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "diff-filter-bar", "label_contains": "Filtered to Other repo files · 1 of 4 files" }]),
    );
    click(&mut app, "inspector-tab-activity");
    click(&mut app, "inspector-tab-diff");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "diff-filter-bar" }]),
    );
}

#[test]
fn the_map_zooms_and_fits() {
    let mut app = opened(true);
    answer(&mut app, changes());
    click(&mut app, "impact-zoom-reset");
    assert_eq!(app.state().features.impact.zoom, Some(100));
    click(&mut app, "impact-zoom-in");
    assert_eq!(app.state().features.impact.zoom, Some(122));
    click(&mut app, "impact-zoom-out");
    assert_eq!(app.state().features.impact.zoom, Some(100));
    click(&mut app, "impact-zoom-fit");
    assert_eq!(app.state().features.impact.zoom, None);
    click(&mut app, "impact-focus");
    click(&mut app, "impact-fit-changes");
}

#[test]
fn the_header_refreshes_and_opens_the_whole_diff() {
    let mut app = opened(true);
    answer(&mut app, changes());
    app.take_effects();
    click(&mut app, "inspector-refresh-impact");
    assert_eq!(asked(&mut app), [diff()]);
    click(&mut app, "impact-open-diff");
    assert_eq!(app.state().inspector_tab, InspectorTab::Diff);
}

#[test]
fn an_unindexed_repo_offers_to_index_it() {
    let mut app = opened(false);
    answer(&mut app, changes());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "impact-unindexed" }]),
    );
    shots(&mut app, "impact-unindexed");
    app.take_effects();
    click(&mut app, "impact-index");
    assert_eq!(asked(&mut app), [ProjectCommand::ReindexAll {}.into()]);
}

#[test]
fn a_clean_or_missing_repo_says_so() {
    for (body, id, name) in [
        (
            json!({ "available": true, "files": [] }),
            "impact-clean",
            "impact-clean",
        ),
        (
            json!({ "available": false, "error": "not a repository" }),
            "impact-unavailable",
            "impact-unavailable",
        ),
    ] {
        let mut app = opened(true);
        answer(&mut app, body);
        run(&mut app, json!([{ "op": "assert_node", "test_id": id }]));
        shots(&mut app, name);
    }
}

#[test]
fn a_failed_diff_offers_retry() {
    let mut app = opened(true);
    app.state_mut()
        .apply_failure(&diff(), &roger_state::ApiError::local("git is busy"));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "impact-error", "value_contains": "git is busy" }]),
    );
    shots(&mut app, "impact-error");
    app.take_effects();
    click(&mut app, "impact-retry");
    assert_eq!(asked(&mut app), [diff()]);
}

#[test]
fn the_map_is_panned_by_dragging_its_background() {
    let mut app = opened(true);
    answer(&mut app, changes());
    for _ in 0..6 {
        click(&mut app, "impact-zoom-in");
    }
    let canvas = app
        .render_frame()
        .unwrap()
        .interaction
        .scroll("impact-canvas")
        .unwrap()
        .clone();
    let from = Point::new(canvas.bounds.x + 12.0, canvas.bounds.y + 12.0);
    let to = Point::new(from.x + 60.0, from.y + 40.0);
    let offset = |app: &mut TestHarness<_>| {
        let frame = app.render_frame().unwrap();
        frame.interaction.scroll("impact-canvas").unwrap().offset
    };
    let drag = |app: &mut TestHarness<_>, from: Point, to: Point| {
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
    };
    drag(&mut app, to, from);
    assert_eq!(offset(&mut app), Point::new(60.0, 40.0));
    drag(&mut app, from, to);
    assert_eq!(offset(&mut app), Point::new(0.0, 0.0));
}
