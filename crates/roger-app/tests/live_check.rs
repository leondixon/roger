#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, InspectorAction, InspectorTab, PaintCommand, ResolvedTokens, Size, TextMeasurer,
    UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::json;

const SIZES: [(f32, f32); 2] = [(1280.0, 820.0), (1728.0, 1117.0)];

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

fn workspace() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = ["returns-desk", "allotment-map", "parish-notices"]
        .iter()
        .enumerate()
        .map(|(index, name)| Project {
            id: format!("p{index}"),
            name: (*name).into(),
            ticket_prefix: "RET".into(),
            ..Default::default()
        })
        .collect();
    state.tasks = (0..12)
        .map(|index| OrchTask {
            id: format!("otask_{index}"),
            ticket_number: index + 1,
            title: "Add a late fee to printed receipts and keep the totals right".into(),
            status: OrchTaskStatus::Running,
            project_id: Some(format!("p{}", index % 3)),
            ..Default::default()
        })
        .collect();
    state
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn shots(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    for (width, height) in SIZES {
        app.set_viewport(Size::new(width, height));
        for theme in ["Dark", "Light"] {
            let path = format!("{folder}/{name}-{width}-{}.png", theme.to_lowercase());
            app.run_script_json(
                &json!([
                    { "op": "set_theme", "theme": theme },
                    { "op": "wait", "seconds": 0.4 },
                    { "op": "shot", "path": path }
                ])
                .to_string(),
            )
            .unwrap();
        }
    }
    app.set_viewport(Size::new(SIZES[0].0, SIZES[0].1));
}

fn diff_thread() -> AppState {
    let mut state = workspace();
    state.tasks[0].worktree_path = Some("/tmp/returns-desk".into());
    state.task_diffs.insert(
        "otask_0".into(),
        GitDiffResponse {
            available: true,
            branch: Some("roger/add-late-fee-to-printed-receipts-60ecb6".into()),
            summary: "14 files changed, 1204 insertions(+), 388 deletions(-)".into(),
            files: vec![GitDiffFile {
                path: "src/receipts.js".into(),
                status: "modified".into(),
                additions: 1,
                deletions: 1,
                ..Default::default()
            }],
            raw_diff: "diff --git a/src/receipts.js b/src/receipts.js\n--- a/src/receipts.js\n+++ b/src/receipts.js\n@@ -1 +1 @@\n-const fee = 0;\n+const fee = 2;\n".into(),
            ..Default::default()
        },
    );
    state.apply_action(UiAction::OpenInspector {
        task_id: "otask_0".into(),
        tab: InspectorTab::Diff,
    });
    state
}

#[test]
fn long_diff_stats_leave_every_view_tab_in_view() {
    let mut state = diff_thread();
    state.artifacts = vec![OrchArtifact {
        id: "oart_1".into(),
        task_id: "otask_0".into(),
        kind: "doc".into(),
        title: "How the late fee reaches the receipt".into(),
        ..Default::default()
    }];
    let mut app = harness(state);
    let tree = app.render_frame().unwrap().ui_tree;
    let right = |t: &roger_core::UiTree, id: &str| {
        let bounds = t.find_by_test_id(id).unwrap().bounds;
        bounds.x + bounds.width
    };
    assert!(right(&tree, "inspector-close") <= SIZES[0].0);
    let branch = tree.find_by_test_id("inspector-diff-branch").unwrap().bounds;
    let summary = tree.find_by_test_id("inspector-diff-summary").unwrap().bounds;
    assert!(summary.x + summary.width - branch.x <= 222.0);
    for tab in ["activity", "diff", "impact", "guide"] {
        assert!(tree.find_by_test_id(&format!("inspector-tab-{tab}")).is_some());
    }
    app.set_viewport(Size::new(SIZES[1].0, SIZES[1].1));
    let wide = app.render_frame().unwrap().ui_tree;
    let list = right(&wide, "inspector-tabs");
    for tab in ["activity", "diff", "impact", "guide"] {
        assert!(
            right(&wide, &format!("inspector-tab-{tab}")) <= list + 1.0,
            "{tab} is cut off at wide viewport"
        );
    }
    assert!(right(&wide, "inspector-close") <= SIZES[1].0);
    app.set_viewport(Size::new(SIZES[0].0, SIZES[0].1));
    shots(&mut app, "header");
}

#[test]
fn inline_code_in_the_activity_headline_is_set_as_code() {
    let mut state = workspace();
    state.features.inspector.summaries.insert(
        "otask_0".into(),
        OrchActivitySummary {
            task_id: "otask_0".into(),
            headline: "Charging `lateFee()` on `receipts.js` and checking `npm test`".into(),
            ..Default::default()
        },
    );
    state.apply_action(UiAction::OpenInspector {
        task_id: "otask_0".into(),
        tab: InspectorTab::Activity,
    });
    let mut app = harness(state);
    let tree = app.render_frame().unwrap().ui_tree;
    assert_eq!(
        tree.find_by_test_id("inspector-headline").unwrap().label,
        "Charging `lateFee()` on `receipts.js` and checking `npm test`"
    );
    shots(&mut app, "headline");
}

#[test]
fn a_script_artifact_is_shown_as_numbered_code() {
    let mut state = workspace();
    state.artifacts = vec![OrchArtifact {
        id: "oart_1".into(),
        task_id: "otask_0".into(),
        kind: "script".into(),
        title: "Recount the till".into(),
        content: Some(
            "# Recount the till\nset -euo pipefail\nfor file in till/*.csv; do\n  wc -l \"$file\"\ndone"
                .into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::OpenInspector {
        task_id: "otask_0".into(),
        tab: InspectorTab::Artifacts,
    });
    state.apply_action(InspectorAction::ShowArtifact("oart_1".into()).into());
    let mut app = harness(state);
    app.run_script_json(
        &json!([
            { "op": "assert_node", "test_id": "artifact-script-line-1", "label_contains": "# Recount the till" },
            { "op": "assert_node", "test_id": "artifact-script-line-4", "label_contains": "  wc -l" },
            { "op": "assert_node", "test_id": "artifact-mode-read", "label_contains": "Formatted" },
            { "op": "assert_node", "test_id": "artifact-language", "label_contains": "bash" },
            { "op": "assert_absent", "test_id": "artifact-mode-split" }
        ])
        .to_string(),
    )
    .unwrap();
    shots(&mut app, "script");
}

#[test]
fn planet_names_are_backed_so_robots_do_not_show_through() {
    let mut state = workspace();
    let waiting = state.tasks.clone();
    for (round, status) in [OrchTaskStatus::NeedsDecision, OrchTaskStatus::ReadyToShip]
        .into_iter()
        .enumerate()
    {
        state.tasks.extend(waiting.iter().map(|task| OrchTask {
            id: format!("{}-{round}", task.id),
            status,
            ..task.clone()
        }));
    }
    state.decisions = state
        .tasks
        .iter()
        .filter(|task| task.status == OrchTaskStatus::NeedsDecision)
        .map(|task| OrchDecision {
            id: format!("odec-{}", task.id),
            task_id: task.id.clone(),
            kind: "decision".into(),
            title: "Which rounding".into(),
            status: "pending".into(),
            ..Default::default()
        })
        .collect();
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
    let mut app = harness(state);
    let painted = app.render_frame().unwrap().paint_list.commands;
    for name in ["returns-desk", "allotment-map", "parish-notices"] {
        let (at, text) = painted
            .iter()
            .enumerate()
            .rev()
            .find_map(|(at, command)| match command {
                PaintCommand::Text { bounds, text, .. } if text == name => Some((at, *bounds)),
                _ => None,
            })
            .unwrap();
        let sky = painted
            .iter()
            .position(|command| matches!(command, PaintCommand::Orbit25 { .. }))
            .unwrap();
        assert!(at > sky, "{name} must be drawn above the orbit scene");
        assert!(
            painted[sky..at].iter().any(|command| matches!(
                command,
                PaintCommand::Text { text: shadow, .. } if shadow == name
            )),
            "{name} has no text shadow behind it"
        );
        assert!(
            !painted[sky..at].iter().any(|command| matches!(
                command,
                PaintCommand::Rect { bounds, fill, .. }
                    if fill.a > 0.5
                        && bounds.x <= text.x
                        && bounds.x + bounds.width >= text.x + text.width
                        && bounds.height < 30.0
                        && bounds.y <= text.y
                        && bounds.y + bounds.height >= text.y
            )),
            "{name} should not have a solid pill behind it"
        );
    }
    shots(&mut app, "orbit");
}
