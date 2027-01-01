#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, FrameOutput, PaintCommand, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::json;

const DECLUTTER: &str = "otask_982e8196-ff2c-44e0-af67-f64a4016f264";
const STALE: &str = "otask_2bed936b-b2ec-40d8-88c2-23a7c19b3a2d";
const UNTICKETED: &str = "otask_20ed8f77-a549-4538-9151-5411d4c49ff6";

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

fn thread(id: &str, title: &str, ticket_number: i64, work_key: Option<&str>) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: title.into(),
        ticket_number,
        work_key: work_key.map(str::to_string),
        status: OrchTaskStatus::Running,
        project_id: Some("p1".into()),
        ..Default::default()
    }
}

fn chat_saying(content: &str) -> TestHarness<impl ViewRenderer> {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![
        thread(DECLUTTER, "Declutter the Plan card", 7, Some("ROGR-601")),
        thread(STALE, "Stop showing old state", 8, None),
        thread(UNTICKETED, "Fix stuck threads", 0, None),
    ];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.standalone_chats = vec![OrchStandaloneChat {
        id: "c1".into(),
        messages: vec![OrchStandaloneChatMessage {
            id: "m1".into(),
            chat_id: "c1".into(),
            role: "assistant".into(),
            content: content.into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.features.chats.standalone_open = true;
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn chips(frame: &FrameOutput) -> Vec<(String, String)> {
    frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| &text.spans)
        .filter_map(|span| Some((span.text.clone(), span.pill.as_ref()?.suffix.clone())))
        .collect()
}

fn painted(frame: &FrameOutput) -> String {
    frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| &text.spans)
        .map(|span| span.text.as_str())
        .collect()
}

#[test]
fn every_way_a_reply_names_a_thread_reads_as_its_live_chip() {
    let mut app = chat_saying(&format!(
        "Started ROGR-601, `ORC-8` and [that fix](status:{UNTICKETED}).\n\n\
         - `{DECLUTTER}`\n- `task_id: {STALE}`\n- {UNTICKETED}\n\n\
         Not threads: ROGR-999 and `cargo test`."
    ));
    let frame = app.render_frame().unwrap();
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        let steps = json!([{ "op": "shot", "path": format!("{folder}/chat-mentions.png") }]);
        app.run_script_json(&steps.to_string()).unwrap();
    }
    let building = |name: &str| (name.to_string(), "Building".to_string());
    assert_eq!(
        chips(&frame),
        [
            building("ROGR-601"),
            building("ORC-8"),
            building("Fix stuck threads"),
            building("ROGR-601"),
            building("ORC-8"),
            building("Fix stuck threads"),
        ]
    );
    let text = painted(&frame);
    assert!(!text.contains("otask_"), "{text}");
    assert!(
        text.contains("ROGR-999") && text.contains("cargo test"),
        "{text}"
    );
}

#[test]
fn clicking_a_thread_named_in_a_reply_opens_its_card() {
    for reply in ["See ROGR-601.".to_string(), format!("See `{DECLUTTER}`.")] {
        let mut app = chat_saying(&reply);
        let frame = app.render_frame().unwrap();
        let chip = frame
            .hit_regions
            .iter()
            .filter_map(|region| region.test_id.clone())
            .find(|id| id.starts_with(&format!("inline-ref:{DECLUTTER}#")))
            .unwrap();
        let steps = json!([
            { "op": "click", "test_id": chip },
            { "op": "assert_node", "test_id": "thread-card" }
        ]);
        app.run_script_json(&steps.to_string()).unwrap();
        assert_eq!(app.state().thread_card_task_id.as_deref(), Some(DECLUTTER));
    }
}
