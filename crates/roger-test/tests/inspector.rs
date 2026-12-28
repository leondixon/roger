#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    DesignViewport, InputEvent, InspectorTab, Modifiers, NativeEvent, Point, PointerButton,
    ResolvedTokens, Size, TextMeasurer, ThemeMode, UiAction, ViewMode, WebAuth, WebContent,
    WebEvent, WebEventKind, WebSurface,
};
use roger_kit::Interaction;
use roger_protocol::{
    ChangeGuideResponse, GitDiffResponse, HunkReview, HunkVerdict, LoopMode, LoopPhase,
    OrchActivityStep, OrchActivitySummary, OrchArtifact, OrchLoopCheckResult, OrchLoopConfig,
    OrchLoopState, OrchQueuedMessage, OrchTask, OrchTaskStatus, ReviewHunk, ReviewLevel,
    ReviewStory,
};
use roger_state::features::diff::DIFF_LIST;
use roger_state::features::guide::GUIDE_LIST;
use roger_state::{AppState, ConnectionStatus};
use roger_test::{FnViewRenderer, TestHarness};
use roger_tokens::TokenStore;
use serde_json::json;

type Render = fn(
    &AppState,
    &ResolvedTokens,
    Size,
    ViewMode,
    f32,
    &Interaction,
    &dyn TextMeasurer,
) -> anyhow::Result<FrameOutput>;
type Harness = TestHarness<FnViewRenderer<Render>>;
type FrameOutput = roger_core::FrameOutput;

const PATCH: &str = "@@ -1,4 +1,5 @@\n use std::time::Duration;\n-pub fn fetch(city: &str) -> Report {\n-    request(city)\n+pub fn fetch(cache: &mut Cache, city: &str) -> Report {\n+    // why: the service rate limits.\n+    cache.get_or_insert(city, Duration::from_secs(600), || request(city))\n }\n";

fn render(
    state: &AppState,
    tokens: &ResolvedTokens,
    viewport: Size,
    mode: ViewMode,
    time: f32,
    ui: &Interaction,
    measurer: &dyn TextMeasurer,
) -> anyhow::Result<FrameOutput> {
    Ok(roger_views::render_view_with(
        state, tokens, viewport, mode, time, ui, 1, measurer,
    ))
}

fn harness(state: AppState) -> Harness {
    let renderer = FnViewRenderer(render as Render);
    let mut harness =
        TestHarness::new(state, TokenStore::embedded(), renderer).expect("an offscreen renderer");
    harness.set_viewport(Size::new(1280.0, 820.0));
    harness
}

fn run(harness: &mut Harness, steps: &str) {
    harness
        .run_script_json(steps)
        .unwrap_or_else(|error| panic!("{error:#}"));
}

fn shoot(harness: &mut Harness, name: &str) {
    let Some(folder) = std::env::var_os("ROGER_SHOTS") else {
        return;
    };
    for (theme, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
        harness.state_mut().apply_action(UiAction::SetTheme(theme));
        let path = std::path::Path::new(&folder).join(format!("{name}-{suffix}.png"));
        harness.shot_png(path).expect("a screenshot");
    }
}

fn task() -> OrchTask {
    OrchTask {
        id: "t1".into(),
        ticket_number: 7,
        title: "Cache the weather lookups".into(),
        goal: "Stop the dashboard from calling the weather service on every render.".into(),
        status: OrchTaskStatus::Running,
        project_id: Some("p1".into()),
        branch: Some("roger/weather-cache".into()),
        base_branch: Some("main".into()),
        worktree_path: Some("/tmp/wt".into()),
        model: "sonnet".into(),
        created_at: "2026-12-26T10:00:00Z".into(),
        updated_at: "2026-12-26T10:00:00Z".into(),
        merge_queued: true,
        loop_config: Some(OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("cargo test -p weather".into()),
            ..Default::default()
        }),
        loop_state: Some(OrchLoopState {
            iteration: 2,
            phase: LoopPhase::Running,
            last_check: Some(OrchLoopCheckResult {
                iteration: 1,
                passed: false,
                exit_code: Some(101),
                duration_ms: 4200,
                output_tail: "test cache::expires ... FAILED".into(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        queued_messages: vec![OrchQueuedMessage {
            id: "q1".into(),
            content: "Also cache the air quality call.".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn summary() -> OrchActivitySummary {
    OrchActivitySummary {
        task_id: "t1".into(),
        headline: "Adding a time-based cache in front of the weather client".into(),
        current_focus: Some("Running the expiry tests".into()),
        steps: vec![
            OrchActivityStep {
                phase: "Research".into(),
                summary: "Read the client and found three call sites.".into(),
                status: "done".into(),
            },
            OrchActivityStep {
                phase: "Implement".into(),
                summary: "Writing the cache and its expiry rule.".into(),
                status: "in_progress".into(),
            },
        ],
        source: "helium".into(),
        ..Default::default()
    }
}

fn diff() -> GitDiffResponse {
    let raw = (0..18)
        .map(|i| {
            format!("diff --git a/src/weather/client{i}.rs b/src/weather/client{i}.rs\nindex 1..2 100644\n--- a/src/weather/client{i}.rs\n+++ b/src/weather/client{i}.rs\n{PATCH}")
        })
        .collect();
    GitDiffResponse {
        available: true,
        branch: Some("roger/weather-cache".into()),
        summary: "18 files changed".into(),
        raw_diff: raw,
        ..Default::default()
    }
}

fn hunk(key: &str, path: &str, level: ReviewLevel, verdict: HunkVerdict) -> ReviewHunk {
    ReviewHunk {
        key: key.into(),
        path: path.into(),
        level,
        verdict,
        new_start: 2,
        additions: 3,
        deletions: 2,
        patch: PATCH.into(),
        ..Default::default()
    }
}

fn guide() -> ChangeGuideResponse {
    ChangeGuideResponse {
        available: true,
        title: "Cache weather lookups".into(),
        source: "ai".into(),
        summary: "Adds a ten minute cache in front of the weather client.".into(),
        branch: Some("roger/weather-cache".into()),
        base_ref: Some("main".into()),
        scope: "branch".into(),
        review: HunkReview {
            hunks: vec![
                hunk(
                    "a",
                    "src/weather/client.rs",
                    ReviewLevel::Critical,
                    HunkVerdict::Review,
                ),
                hunk(
                    "b",
                    "src/weather/cache.rs",
                    ReviewLevel::Medium,
                    HunkVerdict::Review,
                ),
                hunk("d", "Cargo.lock", ReviewLevel::Low, HunkVerdict::Mechanical),
            ],
            stories: vec![ReviewStory {
                id: "s1".into(),
                title: "Caching the client".into(),
                summary: "Every fetch now goes through the cache first.".into(),
                level: ReviewLevel::High,
                hunk_keys: vec!["a".into(), "b".into()],
            }],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn artifact(id: &str, kind: &str, title: &str, content: &str) -> OrchArtifact {
    serde_json::from_value(json!({
        "id": id, "task_id": "t1", "kind": kind, "title": title, "content": content,
        "version": 1, "created_at": "2026-12-26T09:00:00Z"
    }))
    .unwrap()
}

fn seeded() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:1", false);
    state.connection = ConnectionStatus::Connected;
    let other = OrchTask {
        id: "t2".into(),
        title: "Second thread".into(),
        ..task()
    };
    state.tasks = vec![task(), other];
    let inspector = &mut state.features.inspector;
    inspector.summaries.insert("t1".into(), summary());
    state.task_diffs.insert("t1".into(), diff());
    state.features.guide.guides.insert("t1".into(), guide());
    state.artifacts = vec![
        artifact("plan", "spec", "Cache design", "# Cache\n\nTen minutes per city."),
        artifact("mock", "mockup", "Forecast card", "<main>Forecast</main>"),
        artifact("shot", "image", "Before and after", "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='800' height='500'><rect width='100%25' height='100%25' fill='steelblue'/></svg>"),
    ];
    state
}

fn press(harness: &mut Harness, point: Point) {
    let button = PointerButton::Primary;
    let modifiers = Modifiers::default();
    let events = [
        InputEvent::PointerMove(point),
        InputEvent::PointerDown {
            point,
            button,
            modifiers,
        },
        InputEvent::PointerUp { point, button },
    ];
    for event in events {
        harness.send(event).expect("a pointer event");
    }
}

fn open(harness: &mut Harness, tab: InspectorTab) {
    harness.state_mut().apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab,
    });
}

fn surface(harness: &mut Harness, id: &str) -> Option<WebSurface> {
    let frame = harness.render_frame().expect("a frame");
    frame.web_surfaces.into_iter().find(|s| s.id == id)
}

fn page_says(harness: &mut Harness, surface_id: &str, message: serde_json::Value) {
    harness
        .state_mut()
        .apply_native_event(NativeEvent::Web(WebEvent {
            surface_id: surface_id.into(),
            kind: WebEventKind::Message(message.to_string()),
        }));
}

#[test]
fn the_activity_diff_and_guide_tabs_render_and_take_keys() {
    let mut harness = harness(seeded());
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[{"op":"assert_node","test_id":"inspector-tabs","label_contains":"Thread views"}]"#,
    );
    shoot(&mut harness, "inspector-activity");

    run(
        &mut harness,
        r#"[{"op":"click","test_id":"inspector-tab-diff"},{"op":"type_text","text":"j"}]"#,
    );
    assert!(harness.state().features.diff.focused.is_some());
    assert_eq!(harness.state().composer_text, "");
    shoot(&mut harness, "inspector-diff");

    run(
        &mut harness,
        r#"[{"op":"click","test_id":"inspector-tab-guide"},{"op":"type_text","text":"j"},{"op":"type_text","text":"v"}]"#,
    );
    shoot(&mut harness, "inspector-guide");
}

#[test]
fn text_in_the_diff_and_guide_can_be_selected_without_line_numbers() {
    let mut harness = harness(seeded());
    for (tab, region) in [
        (InspectorTab::Diff, DIFF_LIST),
        (InspectorTab::ReviewGuide, GUIDE_LIST),
    ] {
        open(&mut harness, tab);
        let frame = harness.render_frame().expect("a frame");
        let list = frame.ui_tree.find_by_test_id(region).expect("the list");
        press(
            &mut harness,
            Point::new(list.bounds.x + 140.0, list.bounds.center().y),
        );
        harness.press_key("cmd+a").expect("select all");
        harness.render_frame().expect("a frame");
        let selected = harness
            .ui()
            .selection()
            .unwrap_or_else(|| panic!("no selection in {region}"));
        assert_eq!(selected.region, region);
        assert!(selected.text.contains("request(city)"), "{}", selected.text);
        for line in selected.text.lines() {
            assert!(!line.starts_with(|c: char| c.is_ascii_digit()), "{line}");
        }
    }
}

#[test]
fn artifacts_are_listed_and_each_kind_gets_its_view() {
    let mut harness = harness(seeded());
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"inspector-artifact-tab-plan"},
            {"op":"click","test_id":"inspector-all-artifacts"},
            {"op":"assert_node","test_id":"artifact-rail","label_contains":"All thread artifacts"},
            {"op":"assert_node","test_id":"artifact-rail-mock","label_contains":"Forecast card"}
        ]"#,
    );
    shoot(&mut harness, "artifacts-document");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"artifact-rail-shot"},
            {"op":"assert_node","test_id":"artifact-image","label_contains":"Before and after"}
        ]"#,
    );
    shoot(&mut harness, "artifacts-image");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"artifact-rail-close"},
            {"op":"assert_absent","test_id":"artifact-rail"}
        ]"#,
    );
}

#[test]
fn the_design_canvas_loads_the_preview_and_pins_what_was_clicked() {
    let mut harness = harness(seeded());
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"inspector-artifact-tab-mock"},
            {"op":"assert_node","test_id":"design-toolbar","label_contains":"Canvas tools"}
        ]"#,
    );
    let wide = surface(&mut harness, "artifact-design-mock").expect("a preview");
    assert_eq!(
        wide.content,
        WebContent::Url {
            url: "http://127.0.0.1:1/api/orchestrator/artifacts/mock/preview?v=1".into(),
            auth: WebAuth::Backend,
        }
    );
    assert!(
        wide.bounds.width > 800.0 && wide.bounds.height > 300.0,
        "{wide:?}"
    );

    run(
        &mut harness,
        r#"[{"op":"click","test_id":"design-mobile"}]"#,
    );
    let narrow = surface(&mut harness, "artifact-design-mock").expect("a preview");
    let shown = harness.render_frame().expect("a frame");
    let frame = shown.ui_tree.find_by_test_id("design-frame").expect("a frame");
    assert!((frame.bounds.width - 390.0).abs() < 1.0, "{:?}", frame.bounds);
    assert!((narrow.bounds.width - 388.0).abs() < 1.0, "{narrow:?}");
    let view = harness.state().design_view("mock").expect("a canvas");
    assert_eq!(view.viewport, DesignViewport::Mobile);

    page_says(
        &mut harness,
        "artifact-design-mock",
        json!({
            "type": "roger:ready",
            "variants": [{ "id": "a", "label": "Compact" }, { "id": "b", "label": "Roomy" }],
            "activeVariantId": "a"
        }),
    );
    page_says(
        &mut harness,
        "artifact-design-mock",
        json!({
            "type": "roger:pin-click", "selector": "main > h1", "elementLabel": "Heading",
            "xPct": 40, "yPct": 10, "variantId": "a"
        }),
    );
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"design-variant-b","label_contains":"Roomy"},
            {"op":"assert_node","test_id":"design-pin","label_contains":"Drop a pin"}
        ]"#,
    );
    shoot(&mut harness, "artifacts-design-pin");
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"design-pin-cancel"},
            {"op":"assert_absent","test_id":"design-pin"},
            {"op":"click","test_id":"design-live-edit"},
            {"op":"assert_node","test_id":"design-editor"}
        ]"#,
    );
    let beside = surface(&mut harness, "artifact-design-mock").expect("a preview");
    assert!(beside.bounds.width > 300.0, "{beside:?}");
    shoot(&mut harness, "artifacts-design-edit");
}

#[test]
fn queued_follow_ups_are_edited_removed_and_sent_from_the_tray() {
    let mut state = seeded();
    state.tasks[0].status = OrchTaskStatus::Paused;
    state.tasks[0].queued_messages[0].attachments = vec![serde_json::from_value(json!({
        "id": "a1", "original_name": "gauge.png", "mime": "image/png", "size": 4,
        "url": "/api/attachments/a1", "path": "/tmp/gauge.png", "is_image": true,
        "created_at": "2026-12-26T09:00:00Z"
    }))
    .unwrap()];
    let mut harness = harness(state);
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"inspector-queued","label_contains":"Queued follow-up messages"},
            {"op":"assert_node","test_id":"inspector-queued-send-now","label_contains":"Send now"},
            {"op":"assert_node","test_id":"inspector-queued-image-a1","label_contains":"Preview gauge.png"},
            {"op":"click","test_id":"inspector-queued-edit-q1"},
            {"op":"assert_node","test_id":"inspector-queued-editor"},
            {"op":"click","test_id":"inspector-queued-cancel"},
            {"op":"assert_node","test_id":"inspector-queued-delete-q1","label_contains":"Cancel queued message"}
        ]"#,
    );
    shoot(&mut harness, "inspector-queued");
}

#[test]
fn a_document_keeps_its_side_chat_button_on_screen_in_a_narrow_window() {
    let mut state = seeded();
    state.artifacts[0].path = Some("docs/plans/2026-12-26-weather-lookup-cache-design.md".into());
    let mut harness = harness(state);
    open(&mut harness, InspectorTab::Artifacts);
    for width in [1280.0, 960.0] {
        harness.set_viewport(Size::new(width, 700.0));
        harness.state_mut().features.artifacts.open = Some("plan".into());
        let frame = harness.render_frame().expect("a frame");
        for id in ["artifact-notes-chip", "inspector-close"] {
            let node = frame.ui_tree.find_by_test_id(id).expect(id);
            let right = node.bounds.x + node.bounds.width;
            assert!(right <= width, "{id} ends at {right} of {width}");
        }
        let frame = harness.render_frame().expect("a frame");
        let title = frame.ui_tree.find_by_test_id("inspector-thread-switcher");
        let key = frame.ui_tree.find_by_test_id("inspector-ticket-key");
        if let (Some(title), Some(key)) = (title, key) {
            let end = title.bounds.x + title.bounds.width;
            assert!(end <= key.bounds.x, "{:?} {:?}", title.bounds, key.bounds);
        }
        shoot(&mut harness, &format!("artifact-header-{width}"));
    }
}

#[test]
fn slack_sits_open_on_a_wide_window_and_stays_collapsed_once_closed() {
    let mut state = seeded();
    state.settings = Some(roger_protocol::AppSettings {
        slack_bot_token: "set".into(),
        ..Default::default()
    });
    let mut harness = harness(state);
    harness.set_viewport(Size::new(1440.0, 900.0));
    run(
        &mut harness,
        r#"[
            {"op":"assert_node","test_id":"slack-panel"},
            {"op":"click","test_id":"slack-panel-close"},
            {"op":"assert_absent","test_id":"slack-panel"},
            {"op":"assert_node","test_id":"slack-pill"}
        ]"#,
    );
    assert!(harness.state().prefs.slack_pane_collapsed);
    harness.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut harness,
        r#"[{"op":"click","test_id":"slack-pill"},{"op":"assert_node","test_id":"slack-panel"}]"#,
    );
    assert!(harness.state().prefs.slack_pane_collapsed);
}

#[test]
fn an_at_mention_shows_the_highlighted_issue_beside_the_list() {
    let mut state = seeded();
    state.linear_issues = vec![serde_json::from_value(json!({
        "id": "lin-4", "identifier": "ACME-4", "title": "Show the air quality index",
        "url": "https://linear.app/acme/issue/ACME-4",
        "state": {"name": "Todo", "type": "unstarted"}
    }))
    .unwrap()];
    let mut harness = harness(state);
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[
            {"op":"click","test_id":"inspector-input"},
            {"op":"type_text","text":"@"},
            {"op":"assert_node","test_id":"inspector-input-mention-preview","label_contains":"Preview of ACME-4"}
        ]"#,
    );
    shoot(&mut harness, "mention-preview");
}

fn long_plan() -> AppState {
    let mut state = seeded();
    let filler: String = (1..=60).map(|i| format!("Paragraph {i}.\n\n")).collect();
    state.artifacts[0].content = Some(format!("# Cache\n\n{filler}Ten minutes per city.\n"));
    state
}

fn scrolled_down(harness: &mut Harness) -> bool {
    let frame = harness.render_frame().expect("a frame");
    let regions = &frame.interaction.scrolls;
    regions
        .iter()
        .any(|region| region.id == "artifact-read-plan" && region.offset.y > 200.0)
}

#[test]
fn view_in_artifact_scrolls_from_the_side_chat_to_its_passage() {
    let mut state = long_plan();
    let chat = serde_json::from_value(json!({
        "id": "c1", "artifact_id": "plan", "task_id": "t1", "status": "open",
        "anchor_kind": "text",
        "anchor": {
            "id": "a1", "kind": "text", "label": "Passage", "text": "Ten minutes per city."
        },
        "created_at": "2026-12-26T09:00:00Z", "updated_at": "2026-12-26T09:00:00Z"
    }))
    .expect("a side chat");
    state.features.chats.artifact_side_chats = vec![chat];
    let mut harness = harness(state);
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[{"op":"click","test_id":"inspector-artifact-tab-plan"}]"#,
    );
    let toggle = roger_core::DocumentAction::ToggleSideChat("plan".into());
    let show = roger_core::ArtifactsAction::Document(toggle);
    harness.state_mut().apply_action(show.into());
    assert!(!scrolled_down(&mut harness), "starts at the top");
    run(
        &mut harness,
        r#"[{"op":"click","test_id":"artifact-chat-view"}]"#,
    );
    assert!(scrolled_down(&mut harness), "scrolled to the passage");
    shoot(&mut harness, "artifact-side-chat-view");
}

#[test]
fn picking_a_comment_scrolls_the_document_to_its_passage() {
    let mut state = long_plan();
    let chat = serde_json::from_value(json!({
        "id": "c1", "artifact_id": "plan", "task_id": "t1", "status": "open",
        "title": "Why ten?",
        "anchor_kind": "text",
        "anchor": {
            "id": "a1", "kind": "text", "label": "Passage", "text": "Ten minutes per city."
        },
        "created_at": "2026-12-26T09:00:00Z", "updated_at": "2026-12-26T09:00:00Z"
    }))
    .unwrap();
    state.features.chats.artifact_side_chats = vec![chat];
    let mut harness = harness(state);
    open(&mut harness, InspectorTab::Activity);
    run(
        &mut harness,
        r#"[{"op":"click","test_id":"inspector-artifact-tab-plan"}]"#,
    );
    assert!(!scrolled_down(&mut harness), "starts at the top");
    run(
        &mut harness,
        r#"[{"op":"click","test_id":"artifact-notes-chip"},{"op":"click","test_id":"artifact-chat-view"}]"#,
    );
    assert!(scrolled_down(&mut harness), "scrolled to the passage");
    shoot(&mut harness, "artifact-passage");
}

#[test]
fn a_thread_preview_waits_for_the_pointer_to_rest_and_carries_badges() {
    let mut state = seeded();
    state.apply_action(roger_core::DockAction::Attach("t2".into()).into());
    let mut harness = harness(state);
    run(
        &mut harness,
        r#"[
            {"op":"hover","test_id":"context-thread:t2"},
            {"op":"assert_absent","test_id":"context-thread:t2-preview"},
            {"op":"wait","seconds":0.2},
            {"op":"assert_node","test_id":"context-thread:t2-preview","label_contains":"Second thread"}
        ]"#,
    );
    shoot(&mut harness, "thread-preview");
}
