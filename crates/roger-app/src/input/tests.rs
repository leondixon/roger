//! why: drives the real screens through the same event path as the window.

use crate::hot_loader::HotViewEngine;
use roger_core::{CanvasMode, UiAction};
use roger_kit::Clipboard;
use roger_state::AppState;
use roger_test::TestHarness;
use roger_tokens::TokenStore;
use serde_json::json;

fn app(prepare: impl FnOnce(&mut AppState)) -> TestHarness<HotViewEngine> {
    let mut state = AppState::demo();
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    prepare(&mut state);
    TestHarness::new(state, TokenStore::embedded(), HotViewEngine::static_only()).unwrap()
}

#[test]
fn launcher_edits_text_like_a_native_field() {
    let mut app = app(|_| {});
    app.run_script_json(
        &json!([
            { "op": "type_text", "text": "fix teh build 👩‍👩‍👧" },
            { "op": "press_key", "key": "Backspace" },
            { "op": "press_key", "key": "alt+Left" },
            { "op": "press_key", "key": "alt+Left" },
            { "op": "press_key", "key": "shift+alt+Right" },
            { "op": "assert_focus", "test_id": "launcher-input", "selected_text": "teh" },
            { "op": "type_text", "text": "the" },
            { "op": "assert_node", "test_id": "launcher-input", "value_contains": "fix the build " },
            { "op": "press_key", "key": "cmd+z" },
            { "op": "press_key", "key": "cmd+Right" },
            { "op": "ime_preedit", "text": "にほん" },
            { "op": "press_key", "key": "Enter" },
            { "op": "ime_commit", "text": "日本" },
            { "op": "assert_node", "test_id": "launcher-input", "value_contains": "fix teh build 日本" }
        ])
        .to_string(),
    )
    .unwrap();
    assert_eq!(app.state().composer_text, "fix teh build 日本");

    app.press_key("Enter").unwrap();
    assert!(app.state().composer_text.is_empty());
    app.render_frame().unwrap();
    assert_eq!(app.ui().editors.text("launcher-input"), "");
}

#[test]
fn launcher_grows_upwards_and_stays_on_screen() {
    let mut app = app(|_| {});
    let bounds = |app: &mut TestHarness<HotViewEngine>, id: &str| {
        let frame = app.render_frame().unwrap();
        frame.ui_tree.find_by_test_id(id).unwrap().bounds
    };
    let before = bounds(&mut app, "launcher-pill");
    for _ in 0..30 {
        app.type_text("a longer request that wraps onto the next line. ")
            .unwrap();
    }
    let after = bounds(&mut app, "launcher-pill");
    assert!(after.height > before.height * 2.0);
    assert!((after.bottom() - before.bottom()).abs() < 0.5);
    assert!(after.y > 44.0);
}

#[test]
fn settings_scroll_trap_focus_and_give_it_back() {
    let mut app = app(|_| {});
    app.set_viewport(roger_core::Size::new(900.0, 560.0));
    app.run_script_json(
        &json!([
            { "op": "click", "test_id": "launcher-input" },
            { "op": "press_key", "key": "Tab" },
        ])
        .to_string(),
    )
    .unwrap();
    let before = app.focus().focused_test_id.clone().unwrap();
    app.state_mut().apply_action(UiAction::OpenSettings(
        roger_core::SettingsSection::Providers,
    ));
    let frame = app.render_frame().unwrap();
    let area = frame
        .interaction
        .scroll("settings-scroll-providers")
        .unwrap();
    assert!(area.max_offset().y > 0.0, "section fits, nothing to test");

    let end = area.max_offset().y;
    app.scroll("settings-content", 0.0, 10_000.0).unwrap();
    let frame = app.render_frame().unwrap();
    let area = frame
        .interaction
        .scroll("settings-scroll-providers")
        .unwrap();
    assert_eq!(area.offset.y, end);

    let modal = frame.interaction.layers[0].span;
    for _ in 0..frame.interaction.stops.len() + 3 {
        app.press_key("Tab").unwrap();
        let id = app.focus().focused_test_id.clone().unwrap();
        let frame = app.render_frame().unwrap();
        let node = frame.ui_tree.find_by_test_id(&id).unwrap();
        assert!(modal.contains(node.id), "focus left the dialog: {id}");
        assert!(
            frame.hit_regions.iter().any(|h| h.node_id == node.id),
            "{id} is focused but not visible"
        );
    }

    app.press_key("Escape").unwrap();
    app.render_frame().unwrap();
    assert!(!app.state().settings_open);
    assert_eq!(app.focus().focused_test_id, Some(before));
}

#[test]
fn dropped_and_pasted_files_wait_as_attachments_and_text_goes_to_the_field() {
    let mut app = app(|_| {});
    let names = |app: &TestHarness<HotViewEngine>| {
        let files = &app.state().features.composer.extras["launcher"].attachments;
        files.iter().map(|f| f.name.clone()).collect::<Vec<_>>()
    };
    app.run_script_json(
        &json!([
            { "op": "drop_files", "test_id": "launcher-pill", "paths": ["/tmp/a.png"] },
            { "op": "drop_files", "test_id": "card-head", "paths": ["/tmp/b.png"] },
        ])
        .to_string(),
    )
    .unwrap();
    assert_eq!(names(&app), ["a.png", "b.png"]);

    app.clipboard_mut().text = Some("c.png".into());
    app.clipboard_mut().files = vec!["/tmp/c.png".into()];
    app.press_key("cmd+v").unwrap();
    assert_eq!(names(&app), ["a.png", "b.png", "c.png"]);
    assert_eq!(app.state().composer_text, "");
    app.clipboard_mut().files.clear();
    app.press_key("cmd+v").unwrap();
    assert_eq!(app.state().composer_text, "c.png");
    assert_eq!(names(&app).len(), 3);

    app.state_mut().apply_action(UiAction::OpenSettings(
        roger_core::SettingsSection::Providers,
    ));
    let drop = roger_core::InputEvent::FilesDrop {
        point: roger_core::Point::new(400.0, 300.0),
        paths: vec!["/tmp/d.png".into()],
    };
    assert_eq!(app.send(drop).unwrap(), None);
    assert_eq!(names(&app).len(), 3, "a dialog covers the composer");
}

fn long_chat(state: &mut AppState) {
    let decision = state
        .deck_cards()
        .iter()
        .position(|c| c.decision_id.is_some())
        .expect("the demo has a decision");
    state.apply_action(UiAction::SelectDeckIndex(decision));
    state.apply_action(UiAction::ToggleDecisionDiscuss);
    let (id, question_id) = state.discussed().expect("a card is being discussed");
    let messages = (0..40).map(|i| {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        serde_json::from_value(json!({
            "id": format!("m{i}"), "decision_id": id, "role": role,
            "question_id": question_id.clone().unwrap_or_default(),
            "content": format!("Message {i}. ").repeat(if i % 2 == 0 { 1 } else { 20 }),
        }))
        .expect("a message")
    });
    let messages = messages.collect();
    state.decision_chats.insert(id, messages);
    state.connection = roger_state::ConnectionStatus::Connected;
}

#[test]
fn a_discussion_opens_at_the_end_and_returns_there_on_send() {
    let mut app = app(long_chat);
    let frame = app.render_frame().unwrap();
    let chat = frame
        .interaction
        .scrolls
        .iter()
        .find(|s| s.id.starts_with("dchat:"))
        .unwrap();
    assert!(chat.offset.y > 0.0);
    assert_eq!(chat.offset.y, chat.max_offset().y);
    let id = chat.id.clone();
    let last = frame
        .ui_tree
        .find_by_test_id(&format!("{id}-msg-m39"))
        .unwrap();
    assert!(last.bounds.bottom() <= chat.bounds.bottom() + 1.0);

    app.run_script_json(&json!([{ "op": "scroll", "test_id": id, "dy": -600.0 }]).to_string())
        .unwrap();
    let (decision_id, question_id) = app.state().discussed().unwrap();
    let target = roger_state::features::chats::discussion_target(&decision_id, question_id.as_deref());
    app.state_mut().apply_action(
        roger_core::ChatsAction::Draft {
            target,
            text: "One more?".into(),
        }
        .into(),
    );
    app.state_mut().apply_action(
        roger_core::ChatsAction::SendDiscussion {
            decision_id,
            question_id,
        }
        .into(),
    );
    let frame = app.render_frame().unwrap();
    let chat = frame.interaction.scroll(&id).unwrap();
    assert_eq!(
        chat.offset.y,
        chat.max_offset().y,
        "sending returns to the end"
    );
}

fn open_card(state: &mut AppState, plan: bool) -> String {
    let index = state
        .deck_cards()
        .iter()
        .position(|card| {
            let decision = card.decision_id.as_deref();
            decision
                .and_then(|id| state.decision_by_id(id))
                .is_some_and(|d| (d.kind == "plan") == plan && (!plan || !d.questions.is_empty()))
        })
        .expect("the demo has such a card");
    state.apply_action(UiAction::SelectDeckIndex(index));
    state.deck_cards()[index].decision_id.clone().unwrap()
}

fn proposed_outcome(state: &mut AppState) {
    let decision_id = open_card(state, false);
    let target = roger_state::features::chats::discussion_target(&decision_id, None);
    let message = json!({
        "id": "m1", "decision_id": decision_id, "role": "assistant",
        "content": "Either works.\n\n<decision-outcome>{\"mode\":\"custom\",\
                    \"summary\":\"Ship it on Friday\"}</decision-outcome>",
    });
    let done = roger_protocol::StreamEvent::Done {
        message: Some(message),
        side_chat: None,
    };
    state.apply_stream_event(&target, done);
}

#[test]
fn a_discussion_confirms_clearing_and_applies_what_it_shows() {
    let mut app = app(proposed_outcome);
    app.run_script_json(
        &json!([
            { "op": "click", "test_id": "decision-discuss" },
            { "op": "assert_node", "test_id": "dchat-outcome-m1" },
            { "op": "click", "test_id": "dchat-clear" },
            { "op": "assert_node", "test_id": "dchat-clear-confirm" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "dchat-clear-confirm" },
            { "op": "click", "test_id": "dchat-edit-m1" },
            { "op": "assert_node", "test_id": "dchat-edit", "value_contains": "Ship it on Friday" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "dchat-edit" },
            { "op": "assert_node", "test_id": "decision-discuss-pane" },
            { "op": "click", "test_id": "dchat-apply-m1" },
            { "op": "assert_absent", "test_id": "decision-discuss-pane" }
        ])
        .to_string(),
    )
    .unwrap();
    let (decision_id, _) = {
        let state = app.state_mut();
        state.apply_action(UiAction::ToggleDecisionDiscuss);
        state.discussed().unwrap()
    };
    let (_, note) = app.state().discussion_answer(&decision_id, None);
    assert_eq!(note, "Ship it on Friday");
}

#[test]
fn an_empty_discussion_offers_starters_and_escape_leaves_it() {
    let mut app = app(|state| {
        open_card(state, false);
    });
    app.run_script_json(
        &json!([
            { "op": "click", "test_id": "decision-discuss" },
            { "op": "assert_node", "test_id": "dchat-empty" },
            { "op": "click", "test_id": "dchat-context-toggle" },
            { "op": "assert_node", "test_id": "dchat-option-__other__" },
            { "op": "click", "test_id": "dchat-starter-0" },
            { "op": "type_text", "text": " please" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "decision-discuss-pane" }
        ])
        .to_string(),
    )
    .unwrap();
    let drafts = &app.state().features.chats.drafts;
    assert!(drafts
        .values()
        .any(|draft| draft == "Compare the main trade-offs between these options please"));
}

#[test]
fn quick_entry_wraps_and_submits() {
    let mut app = app(|s| s.view_mode = roger_core::ViewMode::QuickEntry);
    app.set_viewport(roger_core::Size::new(600.0, 172.0));
    app.run_script_json(
        &json!([
            { "op": "type_text", "text": "first" },
            { "op": "press_key", "key": "shift+Enter" },
            { "op": "type_text", "text": "second" },
            { "op": "assert_node", "test_id": "launcher-input", "value_contains": "first\nsecond" },
            { "op": "click", "test_id": "launcher-send" }
        ])
        .to_string(),
    )
    .unwrap();
    let message = app.state_mut().take_quick_submission().unwrap();
    assert_eq!(message.text, "first\nsecond");
    assert_eq!(app.state().composer_text, "first\nsecond");
}

#[test]
fn quick_entry_keeps_an_escape_that_belongs_to_the_input_method() {
    let mut app = app(|s| s.view_mode = roger_core::ViewMode::QuickEntry);
    let escape = || roger_core::InputEvent::KeyDown {
        key: roger_core::KeyCode::Escape,
        modifiers: Default::default(),
    };
    app.type_text("draft").unwrap();
    app.run_script_json(r#"[{ "op": "ime_preedit", "text": "にほん" }]"#)
        .unwrap();
    assert!(app.send(escape()).unwrap().is_some());
    app.run_script_json(r#"[{ "op": "ime_preedit", "text": "" }]"#)
        .unwrap();
    assert_eq!(
        app.send(escape()).unwrap(),
        None,
        "this one hides the window"
    );
    assert_eq!(app.state().composer_text, "draft");
}

#[test]
fn a_screen_at_rest_is_laid_out_once_and_its_state_survives_a_hot_reload() {
    let mut app = app(long_chat);
    app.click_test_id("launcher-input").unwrap();
    app.type_text("draft").unwrap();
    app.render_frame().unwrap();

    let tokens = TokenStore::embedded().resolve(app.state().theme, app.state().accent);
    let json = serde_json::to_string(app.ui()).unwrap();
    let mut ui: roger_kit::Interaction = serde_json::from_str(&json).unwrap();

    let fonts = roger_text::FontEngine::new();
    let mut layouts = 0;
    ui.settle(&tokens, |ui| {
        layouts += 1;
        HotViewEngine::static_only().render_hot(
            app.state(),
            &tokens,
            app.viewport(),
            app.state().view_mode,
            app.time_sec(),
            ui,
            &fonts,
        )
    })
    .unwrap();
    assert_eq!(layouts, 1);
}

#[test]
fn a_long_paste_is_offered_as_a_file() {
    let mut input = super::Input::new();
    input.use_own_clipboard();
    let long = "one line of a log\n".repeat(200);
    input.clipboard.write_text(&long);
    let files = input.clipboard.read_files();
    let path = std::path::Path::new(&files[0]);
    assert_eq!(path.file_name().unwrap(), "pasted-text-201-lines.txt");
    assert_eq!(std::fs::read_to_string(path).unwrap(), long);
    input.clipboard.write_text("short");
    assert!(input.clipboard.read_files().is_empty());
}

#[test]
fn send_message_action_card_edits_queues_and_opens_target_thread() {
    let mut app = app(|state| {
        state.apply_action(roger_core::ChatsAction::SetStandaloneOpen(true).into());
    });
    app.run_script_json(
        &json!([
            { "op": "assert_node", "test_id": "thread-proposal-tprop_demo_send_1" },
            { "op": "click", "test_id": "proposal-edit-tprop_demo_send_1" },
            { "op": "assert_node", "test_id": "proposal-prompt:tprop_demo_send_1" },
            { "op": "click", "test_id": "proposal-prompt:tprop_demo_send_1" },
            { "op": "type_text", "text": " Also log metrics." },
            { "op": "click", "test_id": "proposal-save-tprop_demo_send_1" },
            { "op": "assert_absent", "test_id": "proposal-prompt:tprop_demo_send_1" },
            { "op": "click", "test_id": "proposal-dismiss-tprop_demo_send_1" },
            { "op": "assert_node", "test_id": "proposal-undo-tprop_demo_send_1" },
            { "op": "click", "test_id": "proposal-undo-tprop_demo_send_1" },
            { "op": "click", "test_id": "proposal-start-tprop_demo_send_1" },
            { "op": "assert_node", "test_id": "proposal-open-tprop_demo_send_1" }
        ])
        .to_string(),
    )
    .unwrap();

    let proposal = app
        .state()
        .find_thread_proposal("tprop_demo_send_1")
        .expect("demo send proposal exists");
    assert_eq!(
        proposal.status,
        roger_protocol::ThreadProposalStatus::Started
    );
    assert_eq!(
        proposal.delivery_outcome,
        Some(roger_protocol::ThreadProposalDeliveryOutcome::Queued)
    );
    let target = app
        .state()
        .task_by_id("otask_fruit_3")
        .expect("target demo task exists");
    assert!(target
        .queued_messages
        .iter()
        .any(|m| m.content.contains("Also log metrics.")));

    app.click_test_id("proposal-open-tprop_demo_send_1")
        .unwrap();
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(
        app.state().selected_task_id.as_deref(),
        Some("otask_fruit_3")
    );
}
