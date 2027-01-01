use roger_core::{
    ArtifactsAction, CanvasMode, CardsAction, ChatsAction, FrameOutput, InputEvent, InspectorTab,
    KeyCode, Modifiers, Point, PointerButton, Rect, ResolvedTokens, Role, Size, TextMeasurer,
    ThemeMode, UiAction, UiCommand, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::{
    ApiCommand, ApiResponse, ArtifactCommand, ArtifactReply, ArtifactSideChatResponse,
    AttachedContextItem, CatchUpPoint, CatchUpSource, ChatCommand, ChatReply,
    CreateArtifactSideChatBody, DefineResponse, OrchArtifact, OrchArtifactSideChat, OrchDecision,
    OrchDecisionOption, OrchDecisionQuestion, OrchEvent, OrchPlanSideChat, OrchStandaloneChat,
    OrchStandaloneChatMessage, OrchStandaloneChatStatus, OrchTask, OrchTaskBlocker,
    OrchTaskMessage, OrchTaskStatus, PlanCommand, PlanReply, PlanSideChatResponse, Project,
    ServerEvent, SettingsCommand, StandaloneChatResponse, StreamCommand, StreamEvent, StreamTarget, TaskCommand,
    TaskReply, ThreadCatchUp,
};
use roger_state::features::cards::catch_up::CardCatchUpEntry;
use roger_state::{AppState, BackendEffect};
use roger_test::{point_on, FnViewRenderer, TestHarness};
use roger_tokens::TokenStore;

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

const FIELD: &str = "chat:standalone:a";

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

fn message(id: &str, role: &str, content: &str) -> OrchStandaloneChatMessage {
    OrchStandaloneChatMessage {
        id: id.into(),
        role: role.into(),
        content: content.into(),
        ..Default::default()
    }
}

fn chat(id: &str, title: &str, position: i64) -> OrchStandaloneChat {
    OrchStandaloneChat {
        id: id.into(),
        title: title.into(),
        status: OrchStandaloneChatStatus::Open,
        position,
        ..Default::default()
    }
}

fn test_results(task_id: &str) -> OrchArtifact {
    OrchArtifact {
        id: format!("tests-{task_id}"),
        task_id: task_id.into(),
        kind: "test_results".into(),
        ..Default::default()
    }
}

fn live() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:0", false);
    state.connection = roger_state::ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "ledger".into(),
        name: "Ledger".into(),
        ..Default::default()
    }];
    let mut first = chat("a", "Why the export loses a row", 0);
    first.project_id = Some("ledger".into());
    first.context_items = vec![AttachedContextItem {
        id: "ctx".into(),
        kind: "thread".into(),
        ref_id: "task-7".into(),
        title: "Fix the export".into(),
        ..Default::default()
    }];
    first.messages = vec![
        message("m1", "user", "Why does the export lose its last row?"),
        message(
            "m2",
            "assistant",
            "The writer closes the file before the buffer is flushed, so whatever is still \
             waiting in memory is dropped. Flush it first and the final row is written.",
        ),
    ];
    let mut archived = chat("z", "Naming the release branch", 2);
    archived.status = OrchStandaloneChatStatus::Archived;
    archived.messages = vec![message("m9", "user", "What should we call it?")];
    state.standalone_chats = vec![first, chat("b", "Retry limits for the nightly import job", 1), archived];
    state.active_standalone_chat_id = Some("a".into());
    state
}

fn harness(state: AppState) -> Harness {
    let renderer = FnViewRenderer(render as Render);
    let mut harness =
        TestHarness::new(state, TokenStore::embedded(), renderer).expect("an offscreen renderer");
    harness.set_viewport(Size::new(1280.0, 860.0));
    harness
}

fn opened() -> Harness {
    let mut harness = harness(live());
    dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
    frame(&mut harness);
    harness.take_effects();
    harness
}

fn dispatch(harness: &mut Harness, action: impl Into<UiAction>) {
    harness.state_mut().apply_action(action.into());
}

fn frame(harness: &mut Harness) -> FrameOutput {
    harness.render_frame().expect("a frame")
}

fn shown(harness: &mut Harness, test_id: &str) -> bool {
    point_on(&frame(harness), test_id).is_ok()
}

fn click(harness: &mut Harness, test_id: &str) {
    frame(harness);
    harness
        .click_test_id(test_id)
        .unwrap_or_else(|error| panic!("click {test_id}: {error:#}"));
}

fn keys(harness: &mut Harness, text: &str, chord: &str) {
    frame(harness);
    harness.type_text(text).expect("typing");
    frame(harness);
    harness.press_key(chord).expect("a key");
}

fn sent(harness: &mut Harness) -> Option<String> {
    harness.take_effects().into_iter().find_map(|effect| {
        let BackendEffect::Stream(command) = effect else {
            return None;
        };
        match *command {
            StreamCommand::StandaloneChat { body, .. } => Some(body.content),
            _ => None,
        }
    })
}

fn commands(harness: &mut Harness) -> Vec<ChatCommand> {
    harness
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Chat(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn shoot(harness: &mut Harness, name: &str) {
    let Some(folder) = std::env::var_os("ROGER_SHOTS") else {
        return;
    };
    let themes = [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")];
    for (theme, suffix) in themes {
        dispatch(harness, UiAction::SetTheme(theme));
        frame(harness);
        harness.set_time_sec(harness.time_sec() + 2.0);
        let path = std::path::Path::new(&folder).join(format!("{name}-{suffix}.png"));
        harness.shot_png(path).expect("a screenshot");
    }
}

fn draft(harness: &Harness, chat_id: &str) -> String {
    let target = StreamTarget::StandaloneChat {
        chat_id: chat_id.into(),
    };
    let drafts = &harness.state().features.chats.drafts;
    drafts.get(&target.key()).cloned().unwrap_or_default()
}

#[test]
fn a_typed_question_is_sent_and_its_reply_can_be_stopped() {
    let mut harness = opened();
    shoot(&mut harness, "chat-conversation");
    click(&mut harness, FIELD);
    keys(&mut harness, "And the header?", "Enter");
    assert_eq!(sent(&mut harness).as_deref(), Some("And the header?"));
    assert_eq!(draft(&harness, "a"), "");
    shoot(&mut harness, "chat-waiting");

    let target = StreamTarget::StandaloneChat {
        chat_id: "a".into(),
    };
    let delta = StreamEvent::Delta("The header row is written first.".into());
    harness.state_mut().apply_stream_event(&target, delta);
    let tree = frame(&mut harness).ui_tree;
    assert!(tree.find_by_test_id("standalone-messages:a-live").is_some());
    assert!(tree
        .nodes
        .iter()
        .any(|node| node.label.contains("header row is written")));

    click(&mut harness, &format!("{FIELD}-stop"));
    assert!(harness
        .take_effects()
        .iter()
        .any(|effect| matches!(effect, BackendEffect::StopStream(_))));
}

#[test]
fn a_reply_that_fails_shows_why_and_gives_the_text_back() {
    let mut harness = opened();
    click(&mut harness, FIELD);
    keys(&mut harness, "And the header?", "Enter");
    let target = StreamTarget::StandaloneChat {
        chat_id: "a".into(),
    };
    harness.state_mut().apply_stream_end(
        &target,
        Err(roger_state::client::ApiError::local("the agent exited")),
    );
    assert!(shown(&mut harness, "chat-error"));
    assert_eq!(draft(&harness, "a"), "And the header?");
    shoot(&mut harness, "chat-error");
}

#[test]
fn a_reply_that_returns_no_answer_reports_for_autofix_and_offers_try_again() {
    let mut harness = opened();
    {
        let state = harness.state_mut();
        state.dev_backend_status.enabled = true;
        state.now_ms = 1_000_000;
    }
    click(&mut harness, FIELD);
    keys(&mut harness, "Why did it return empty?", "Enter");
    harness.take_effects();

    let target = StreamTarget::StandaloneChat {
        chat_id: "a".into(),
    };
    let saved_user = serde_json::json!({
        "id": "m-user-2",
        "chat_id": "a",
        "role": "user",
        "content": "Why did it return empty?",
        "attachments": [],
        "thoughts": [],
        "tool_calls": [],
        "context_items": [],
        "created_at": "2026-12-27T17:00:00Z"
    });
    harness.state_mut().inspector_task_id = Some("otask_autofix_unrelated".into());
    harness
        .state_mut()
        .apply_stream_event(&target, StreamEvent::UserMessage(saved_user));
    harness.state_mut().apply_stream_event(
        &target,
        StreamEvent::Error("The agent returned no answer. Try again.".into()),
    );
    harness.state_mut().apply_stream_end(&target, Ok(()));
    harness.state_mut().inspector_task_id = None;

    assert!(shown(&mut harness, "chat-error"));
    assert!(shown(&mut harness, "chat-error-retry"));

    {
        let state = harness.state_mut();
        state.now_ms += 2_000;
        state.send_error_reports(Vec::new);
    }
    let reported: Vec<_> = harness
        .state_mut()
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(cmd) => match *cmd {
                ApiCommand::Settings(SettingsCommand::ReportError { report }) => Some(report),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(reported.len(), 1);
    assert_eq!(
        reported[0].message,
        "The agent returned no answer. Try again."
    );
    assert_eq!(reported[0].task_id, None);

    click(&mut harness, "chat-error-retry");
    let retried = harness.take_effects().into_iter().any(|effect| {
        matches!(
            effect,
            BackendEffect::Stream(ref cmd)
                if matches!(
                    cmd.as_ref(),
                    StreamCommand::StandaloneChat { chat_id, body }
                        if chat_id == "a" && body.retry
                )
        )
    });
    assert!(retried);
    assert!(harness.state().features.chats.reply_error(&target).is_none());
}

#[test]
fn tabs_switch_open_and_close() {
    let mut harness = opened();
    click(&mut harness, "standalone-tab-b");
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("b")
    );
    assert!(shown(&mut harness, "standalone-empty"));
    shoot(&mut harness, "chat-empty");

    click(&mut harness, "standalone-starter-0");
    assert!(sent(&mut harness).is_some());

    click(&mut harness, "standalone-new-tab");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::CreateStandalone { .. }]
    ));

    click(&mut harness, "standalone-close");
    assert!(!shown(&mut harness, "standalone-tab-b"));
    assert!(!harness.state().features.chats.standalone_open);
}

#[test]
fn many_chats_scroll_in_the_side_list_and_the_selected_one_stays_in_view() {
    let mut state = live();
    for position in 3..20 {
        let id = format!("c{position}");
        state
            .standalone_chats
            .push(chat(&id, "A question about the receipts", position));
    }
    let mut harness = harness(state);
    dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
    dispatch(&mut harness, UiAction::SelectStandaloneChat("c19".into()));
    click(&mut harness, "standalone-starter-0");
    frame(&mut harness);

    let shown = frame(&mut harness);
    let bounds = |id: &str| shown.ui_tree.find_by_test_id(id).expect(id).bounds;
    let (list, last) = (bounds("chat-rail-list"), bounds("standalone-tab-c19"));
    assert!(last.width > 100.0, "{last:?}");
    assert!(
        last.y >= list.y - 0.5 && last.bottom() <= list.bottom() + 0.5,
        "{last:?} in {list:?}"
    );
    shoot(&mut harness, "chat-many-chats");
}

#[test]
fn escape_closes_the_chat() {
    let mut harness = opened();
    click(&mut harness, FIELD);
    frame(&mut harness);
    harness.press_key("Escape").expect("a key");
    assert!(!harness.state().features.chats.standalone_open);
}

#[test]
fn a_chat_is_archived_restored_and_deleted() {
    let mut harness = opened();
    click(&mut harness, "standalone-archive");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::PatchStandalone { chat_id, .. }] if chat_id == "a"
    ));

    assert!(!shown(&mut harness, "standalone-restore-z"));
    click(&mut harness, "standalone-archived");
    assert!(shown(&mut harness, "standalone-restore-z"));
    shoot(&mut harness, "chat-archived");
    click(&mut harness, "standalone-delete-z");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::DiscardStandalone { chat_id }] if chat_id == "z"
    ));

    click(&mut harness, "standalone-restore-a");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::PatchStandalone { chat_id, .. }] if chat_id == "a"
    ));
}

#[test]
fn the_footer_no_longer_closes_the_chat() {
    let mut harness = opened();
    assert!(!shown(&mut harness, "standalone-close-tab"));
    assert!(shown(&mut harness, "standalone-start-thread"));
}

#[test]
fn another_model_is_chosen_from_the_menu() {
    let mut harness = opened();
    harness.state_mut().settings = Some(roger_protocol::AppSettings {
        orchestration_chat_agent: "agy".into(),
        orchestration_chat_model: "gemini-4-neon-medium".into(),
        orchestration_chat_fast_agent: "agy".into(),
        orchestration_chat_fast_model: "gemini-helium-medium".into(),
        ..Default::default()
    });
    assert!(shown(&mut harness, "standalone-effort"));
    click(&mut harness, "standalone-model");
    assert!(shown(&mut harness, "standalone-model-default"));
    assert!(shown(&mut harness, "standalone-model-fast"));
    assert!(shown(&mut harness, "standalone-model-agy::gemini-4-neon-medium"));
    assert!(!shown(&mut harness, "standalone-model-agy::gemini-4-neon-high"));
    shoot(&mut harness, "chat-models");
    click(&mut harness, "standalone-model-fast");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::PatchStandalone { chat_id, body }]
            if chat_id == "a" && body.model_override == Some(Some("fast".to_string()))
    ));
    click(&mut harness, "standalone-model");
    click(&mut harness, "standalone-model-agy::gemini-4-neon-medium");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::PatchStandalone { chat_id, body }]
            if chat_id == "a"
                && body.model_override == Some(Some("agy::gemini-4-neon-medium".to_string()))
    ));
    click(&mut harness, "standalone-effort");
    assert!(shown(&mut harness, "standalone-effort-high"));
    click(&mut harness, "standalone-effort-high");
    assert!(matches!(
        commands(&mut harness).as_slice(),
        [ChatCommand::PatchStandalone { chat_id, body }]
            if chat_id == "a"
                && body.model_override == Some(Some("agy::gemini-4-neon-high".to_string()))
    ));
}

#[test]
fn a_thread_is_started_from_the_conversation() {
    let mut harness = opened();
    click(&mut harness, "standalone-start-thread");
    assert!(harness.state().composer_text.contains("last row"));
    assert!(!harness.state().features.chats.standalone_open);
}

fn pick_text(harness: &mut Harness, test_id: &str) {
    let frame = frame(harness);
    let node = frame.ui_tree.find_by_test_id(test_id).expect("the message");
    drag_across(harness, node.bounds);
}

fn pick_words(harness: &mut Harness, words: &str) {
    let frame = frame(harness);
    let bounds = frame
        .ui_tree
        .nodes
        .iter()
        .filter(|node| node.label.contains(words) && node.bounds.width > 0.0)
        .map(|node| node.bounds)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or_else(|| panic!("no text reading {words:?}"));
    drag_across(harness, bounds);
}

fn drag_across(harness: &mut Harness, bounds: Rect) {
    let from = Point::new(bounds.x + 4.0, bounds.y + bounds.height / 2.0);
    let to = Point::new(bounds.x + bounds.width * 0.6, from.y);
    let button = PointerButton::Primary;
    let modifiers = Modifiers::default();
    harness.set_time_sec(harness.time_sec() + 1.0);
    for event in [
        InputEvent::PointerMove(from),
        InputEvent::PointerDown {
            point: from,
            button,
            modifiers,
        },
        InputEvent::PointerMove(to),
        InputEvent::PointerUp { point: to, button },
    ] {
        harness.send(event).expect("a pointer event");
    }
}

#[test]
fn text_picked_from_a_chat_is_quoted_into_it_or_into_the_launcher() {
    let mut harness = opened();
    pick_text(&mut harness, "standalone-messages:a-msg-m2");
    assert!(shown(&mut harness, "selection-quote"));
    shoot(&mut harness, "selection-toolbar");
    click(&mut harness, "selection-quote");
    frame(&mut harness);
    assert!(draft(&harness, "a").contains('“'));
    assert!(!shown(&mut harness, "selection-toolbar"));

    pick_text(&mut harness, "standalone-messages:a-msg-m2");
    click(&mut harness, "selection-to-launcher");
    frame(&mut harness);
    assert!(harness.state().composer_text.contains('“'));
}

#[test]
fn text_picked_from_a_chat_opens_contextual_define_popover() {
    let mut harness = opened();
    pick_text(&mut harness, "standalone-messages:a-msg-m2");
    assert!(shown(&mut harness, "selection-define"));
    click(&mut harness, "selection-define");
    frame(&mut harness);
    assert!(!shown(&mut harness, "selection-toolbar"));
    assert!(shown(&mut harness, "define-popover"));
    assert!(shown(&mut harness, "define-term"));
    assert!(shown(&mut harness, "define-loading"));

    let define_cmd = harness
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command)
                if matches!(command.as_ref(), ApiCommand::Task(TaskCommand::Define { .. })) =>
            {
                Some(*command)
            }
            _ => None,
        })
        .expect("clicking Define emits TaskCommand::Define");
    let term = match &define_cmd {
        ApiCommand::Task(TaskCommand::Define { body }) => body.term.clone(),
        _ => unreachable!(),
    };
    harness.state_mut().apply_response(
        &define_cmd,
        ApiResponse::Task(TaskReply::Define(Box::new(DefineResponse {
            term,
            summary: "A concise contextual explanation.".into(),
            in_context: Some("Explains how it is used in this chat message.".into()),
            note: None,
            agent: "agy".into(),
            model: "gemini-helium-high".into(),
            cached: false,
        }))),
    );
    frame(&mut harness);
    assert!(shown(&mut harness, "define-summary"));
    assert!(shown(&mut harness, "define-in-context"));
    assert!(shown(&mut harness, "define-model"));
    assert!(shown(&mut harness, "define-copy"));
    assert!(shown(&mut harness, "define-escalate"));
    click(&mut harness, "define-close");
    frame(&mut harness);
    assert!(!shown(&mut harness, "define-popover"));
}

#[test]
fn text_picked_from_a_chat_opens_a_side_chat_with_the_highlighted_excerpt() {
    let mut harness = opened();
    {
        let source = &mut harness.state_mut().standalone_chats[0];
        source.project_id = Some("proj-1".into());
        source.model_override = Some("claude::sonnet".into());
        source.context_items = vec![
            AttachedContextItem {
                kind: "thread".into(),
                ref_id: "t1".into(),
                title: "Existing thread".into(),
                ..Default::default()
            },
            AttachedContextItem {
                kind: "quote".into(),
                ref_id: "older".into(),
                title: "Older chat".into(),
                snippet: "stale quote".into(),
                ..Default::default()
            },
        ];
    }
    frame(&mut harness);
    pick_text(&mut harness, "standalone-messages:a-msg-m2");
    assert!(shown(&mut harness, "selection-side-chat"));
    click(&mut harness, "selection-side-chat");
    let created_cmd = harness
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command)
                if matches!(*command, ApiCommand::Chat(ChatCommand::CreateStandalone { .. })) =>
            {
                Some(*command)
            }
            _ => None,
        })
        .expect("clicking Side chat emits CreateStandalone");
    let ApiCommand::Chat(ChatCommand::CreateStandalone { ref body }) = created_cmd else {
        unreachable!();
    };
    assert_eq!(body.project_id.as_deref(), Some("proj-1"));
    assert_eq!(body.model_override.as_deref(), Some("claude::sonnet"));
    assert!(body.seed_messages.is_empty());
    assert_eq!(body.context_items.len(), 2);
    assert_eq!(body.context_items[0].kind, "thread");
    assert_eq!(body.context_items[0].ref_id, "t1");
    let quote = &body.context_items[1];
    assert_eq!(quote.kind, "quote");
    assert_eq!(quote.ref_id, "a");
    assert!(!quote.snippet.trim().is_empty());

    let branched = OrchStandaloneChat {
        id: "side-1".into(),
        title: body.title.clone().unwrap_or_default(),
        status: OrchStandaloneChatStatus::Open,
        project_id: body.project_id.clone(),
        model_override: body.model_override.clone(),
        context_items: body.context_items.clone(),
        position: 2,
        ..Default::default()
    };
    harness.state_mut().apply_response(
        &created_cmd,
        ApiResponse::Chat(ChatReply::CreateStandalone(Box::new(
            StandaloneChatResponse {
                side_chat: branched,
            },
        ))),
    );
    let expected_standalone = roger_state::fields::chat_field(&StreamTarget::StandaloneChat {
        chat_id: "side-1".into(),
    });
    let focused_standalone = harness.state_mut().take_effects().into_iter().any(|effect| {
        matches!(
            effect,
            BackendEffect::Ui(UiCommand::Focus { ref id }) if *id == expected_standalone
        )
    });
    assert!(focused_standalone);
    frame(&mut harness);
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("side-1")
    );
    let side_key = StreamTarget::StandaloneChat {
        chat_id: "side-1".into(),
    }
    .key();
    let draft = harness
        .state()
        .features
        .chats
        .drafts
        .get(&side_key)
        .cloned()
        .unwrap_or_default();
    assert!(draft.starts_with('“') && draft.contains('”'), "got draft: {draft:?}");
    assert!(!shown(&mut harness, "standalone-quote-banner"));
    shoot(&mut harness, "selection-chat-side-chat");

    let composer_bounds = harness
        .render_frame()
        .unwrap()
        .ui_tree
        .find_by_test_id(&expected_standalone)
        .expect("standalone side chat composer")
        .bounds;
    harness
        .cmd_click_point(roger_core::Point::new(
            composer_bounds.x + 24.0,
            composer_bounds.y + composer_bounds.height / 2.0,
        ))
        .unwrap();
    frame(&mut harness);
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("a")
    );
    assert!(harness.state().features.chats.highlighted_quote.is_some());
}

const PLAN: &str = "Add a flush before the writer closes the file, then cover it with a test.";
const REPORT: &str = "The flush is in place and the last row is written again.";

fn with_a_plan() -> Harness {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-7".into(),
        title: "Fix the export".into(),
        goal: PLAN.into(),
        ..Default::default()
    }];
    state.artifacts = vec![OrchArtifact {
        id: "spec-1".into(),
        task_id: "task-7".into(),
        kind: "spec".into(),
        title: "Plan".into(),
        content: Some(PLAN.into()),
        ..Default::default()
    }];
    state.task_messages.insert(
        "task-7".into(),
        vec![OrchTaskMessage {
            id: "tm-1".into(),
            task_id: "task-7".into(),
            role: "assistant".into(),
            content: REPORT.into(),
            ..Default::default()
        }],
    );
    state.decisions = vec![OrchDecision {
        id: "plan-1".into(),
        task_id: "task-7".into(),
        kind: "plan".into(),
        status: "pending".into(),
        title: "Flush before closing".into(),
        summary: PLAN.into(),
        ..Default::default()
    }];
    let mut harness = harness(state);
    dispatch(&mut harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut harness);
    harness.take_effects();
    harness
}

#[test]
fn a_passage_of_a_plan_opens_a_side_chat_or_becomes_a_note() {
    let mut harness = with_a_plan();
    pick_words(&mut harness, "Add a flush");
    shoot(&mut harness, "selection-plan");
    click(&mut harness, "selection-side-chat");
    let side_chat_cmd = harness
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command)
                if matches!(
                    *command,
                    ApiCommand::Plan(PlanCommand::CreateSideChat { ref decision_id, .. })
                        if decision_id == "plan-1"
                ) =>
            {
                Some(*command)
            }
            _ => None,
        })
        .expect("clicking Side chat emits PlanCommand::CreateSideChat");
    harness.state_mut().apply_response(
        &side_chat_cmd,
        ApiResponse::Plan(PlanReply::CreateSideChat(Box::new(PlanSideChatResponse {
            side_chat: OrchPlanSideChat {
                id: "ps-1".into(),
                decision_id: "plan-1".into(),
                task_id: "task-7".into(),
                status: "open".into(),
                title: "Add a flush".into(),
                highlight_text: "Add a flush".into(),
                ..Default::default()
            },
            artifact: None,
            decision: None,
        }))),
    );
    let expected_plan = roger_state::fields::chat_field(&StreamTarget::PlanSideChat {
        chat_id: "ps-1".into(),
    });
    let plan_side_key = StreamTarget::PlanSideChat {
        chat_id: "ps-1".into(),
    }
    .key();
    assert!(harness
        .state()
        .features
        .chats
        .drafts
        .get(&plan_side_key)
        .is_some_and(|draft| draft.contains("“Add a flush”")));
    let focused_plan = harness.state_mut().take_effects().into_iter().any(|effect| {
        matches!(
            effect,
            BackendEffect::Ui(UiCommand::Focus { ref id }) if *id == expected_plan
        )
    });
    assert!(focused_plan);

    let artifact_cmd = ApiCommand::Artifact(ArtifactCommand::CreateSideChat {
        artifact_id: "spec-1".into(),
        body: CreateArtifactSideChatBody::default(),
    });
    harness.state_mut().apply_response(
        &artifact_cmd,
        ApiResponse::Artifact(ArtifactReply::CreateSideChat(Box::new(
            ArtifactSideChatResponse {
                side_chat: OrchArtifactSideChat {
                    id: "as-1".into(),
                    artifact_id: "spec-1".into(),
                    task_id: "task-7".into(),
                    status: "open".into(),
                    title: "Spec note".into(),
                    ..Default::default()
                },
            },
        ))),
    );
    let expected_artifact = roger_state::fields::chat_field(&StreamTarget::ArtifactSideChat {
        chat_id: "as-1".into(),
    });
    let focused_artifact = harness.state_mut().take_effects().into_iter().any(|effect| {
        matches!(
            effect,
            BackendEffect::Ui(UiCommand::Focus { ref id }) if *id == expected_artifact
        )
    });
    assert!(focused_artifact);

    let mut harness = with_a_plan();
    pick_words(&mut harness, "Add a flush");
    click(&mut harness, "selection-quote");
    frame(&mut harness);
    assert!(harness.state().decision_note("plan-1").contains('“'));
    assert!(harness.state().composer_text.is_empty());
}

#[test]
fn a_passage_on_a_plan_question_or_decision_card_quotes_into_its_floating_note() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-q".into(),
        title: "Gift wrap".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "plan-q".into(),
        task_id: "task-q".into(),
        kind: "plan".into(),
        status: "pending".into(),
        title: "Gift wrap plan".into(),
        summary: "Add wrapping fee after discount.".into(),
        questions: vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "What should wrapping cost?".into(),
            section_heading: Some("Price".into()),
            options: vec![
                OrchDecisionOption {
                    id: "o1".into(),
                    label: "Two pounds".into(),
                    description: None,
                    recommended: true,
                    terminal_command: None,
                    routing: None,
                },
                OrchDecisionOption {
                    id: "o2".into(),
                    label: "Free".into(),
                    description: None,
                    recommended: false,
                    terminal_command: None,
                    routing: None,
                },
            ],
            allow_custom: true,
        }],
        ..Default::default()
    }];
    let mut h = harness(state);
    dispatch(&mut h, UiAction::SetCanvasMode(CanvasMode::Cards));
    dispatch(&mut h, UiAction::SetPlanStep(1));
    let f = frame(&mut h);
    assert!(f.ui_tree.find_by_test_id("plan-note-dock").is_some());
    assert!(shown(&mut h, "step-note:plan-q:q1"));
    pick_words(&mut h, "What should wrapping cost?");
    click(&mut h, "selection-quote");
    frame(&mut h);
    assert!(h
        .state()
        .step_note_value("plan-q", "q1")
        .contains("What should wrapping cost?"));
    assert!(h.state().decision_note("plan-q").is_empty());

    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-d".into(),
        title: "Basket storage".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec-1".into(),
        task_id: "task-d".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Keep the basket".into(),
        question: "Where should the basket live?".into(),
        options: vec![OrchDecisionOption {
            id: "o1".into(),
            label: "localStorage".into(),
            description: Some("Survives closing the tab.".into()),
            recommended: true,
            terminal_command: None,
            routing: None,
        }],
        ..Default::default()
    }];
    let mut h = harness(state);
    dispatch(&mut h, UiAction::SetCanvasMode(CanvasMode::Cards));
    let f = frame(&mut h);
    assert!(f.ui_tree.find_by_test_id("decision-note-dock").is_some());
    assert!(shown(&mut h, "note:dec-1"));
    pick_words(&mut h, "Where should the basket live?");
    click(&mut h, "selection-quote");
    frame(&mut h);
    assert!(h
        .state()
        .decision_note("dec-1")
        .contains("Where should the basket live?"));
}

fn open_viewer() -> Harness {
    let mut harness = with_a_plan();
    dispatch(
        &mut harness,
        UiAction::OpenInspector {
            task_id: "task-7".into(),
            tab: InspectorTab::Diff,
        },
    );
    frame(&mut harness);
    harness
}

#[test]
fn text_picked_in_a_cards_steps_is_quoted_to_the_thread_or_the_launcher() {
    let mut harness = with_a_plan();
    harness.state_mut().decisions.clear();
    harness.state_mut().tasks[0].status = OrchTaskStatus::Running;
    dispatch(&mut harness, UiAction::OpenThreadCard("task-7".into()));
    frame(&mut harness);
    click(&mut harness, "card-steps-toggle-task-7");
    pick_words(&mut harness, "The flush is in place");
    shoot(&mut harness, "selection-steps");
    click(&mut harness, "selection-quote");
    frame(&mut harness);
    let field = roger_state::features::composer::composer_field("task-7");
    assert!(harness.state().field_text(&field).contains('“'));

    pick_words(&mut harness, "The flush is in place");
    click(&mut harness, "selection-to-launcher");
    frame(&mut harness);
    assert!(harness.state().composer_text.contains('“'));
}

#[test]
fn a_passage_of_an_artifact_can_also_be_quoted_to_the_thread() {
    let mut harness = open_viewer();
    dispatch(
        &mut harness,
        UiAction::SelectInspectorTab(InspectorTab::Artifacts),
    );
    dispatch(&mut harness, ArtifactsAction::Open("spec-1".into()));
    frame(&mut harness);
    pick_words(&mut harness, "Add a flush");
    shoot(&mut harness, "selection-artifact");
    assert!(shown(&mut harness, "artifact-annotate"));
    assert!(shown(&mut harness, "selection-quote"));
    click(&mut harness, "selection-quote");
    frame(&mut harness);
    assert!(harness.state().inspector_input_text.contains('“'));
}

fn drag_between(harness: &mut Harness, from: Point, to: Point) {
    let button = PointerButton::Primary;
    let modifiers = Modifiers::default();
    harness.set_time_sec(harness.time_sec() + 1.0);
    for event in [
        InputEvent::PointerMove(from),
        InputEvent::PointerDown {
            point: from,
            button,
            modifiers,
        },
        InputEvent::PointerMove(to),
        InputEvent::PointerUp { point: to, button },
    ] {
        harness.send(event).expect("a pointer event");
    }
    frame(harness);
}

fn node_bounds_containing(harness: &mut Harness, words: &str) -> Rect {
    let shown = frame(harness);
    shown
        .ui_tree
        .nodes
        .iter()
        .filter(|node| {
            matches!(node.role, Role::Text | Role::Heading)
                && node.label.contains(words)
                && node.bounds.width > 0.0
        })
        .map(|node| node.bounds)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or_else(|| panic!("no text reading {words:?}"))
}

#[test]
fn review_card_selection_hits_headings_bullets_and_callouts_at_their_actual_bounds() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-review".into(),
        project_id: Some("ledger".into()),
        title: "Fix markdown callout alert reporting".into(),
        status: OrchTaskStatus::Completed,
        changed_code: true,
        latest_summary: [
            "### Capabilities Added",
            "- Stopped GitHub-style markdown callouts (`[!TIP]`) from triggering false errors.",
            "- Preserved accessible callout labels while keeping real error banners reported.",
            "",
            "### Data Contracts",
            "- **Shared Packages / Roger Kit** — Callout blocks now use `Role::Region`.",
            "",
            "> [!TIP]",
            "> **Why / Mental model:** `Role::Alert` means a live application error banner.",
            "",
            "- `cargo clippy --workspace`: passed.",
        ]
        .join("\n"),
        ..Default::default()
    }];
    state.artifacts = vec![test_results("task-review")];
    let mut harness = harness(state);
    dispatch(&mut harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut harness);
    harness.take_effects();

    let bullet = node_bounds_containing(&mut harness, "Stopped GitHub-style markdown callouts");
    let callout = node_bounds_containing(&mut harness, "Why / Mental model:");
    assert!(bullet.bottom() < callout.y);

    drag_between(
        &mut harness,
        Point::new(bullet.x + 2.0, bullet.y + 8.0),
        Point::new(bullet.x + 180.0, bullet.y + 8.0),
    );
    let selected = harness
        .ui()
        .selection()
        .expect("bullet selection should exist")
        .clone();
    shoot(&mut harness, "selection-review");
    assert!(selected.text.contains("Stopped"), "got {:?}", selected.text);
    assert!(
        !selected.text.contains("Mental model"),
        "bullet drag must not snap to callout: {:?}",
        selected.text
    );
    assert!(
        selected.bounds.y >= bullet.y - 4.0 && selected.bounds.bottom() <= bullet.bottom() + 4.0,
        "highlight {:?} should stay within bullet {:?}",
        selected.bounds,
        bullet
    );

    harness
        .send(InputEvent::KeyDown {
            key: KeyCode::Escape,
            modifiers: Modifiers::default(),
        })
        .expect("escape clears selection");
    frame(&mut harness);

    let heading = node_bounds_containing(&mut harness, "Capabilities Added");
    drag_between(
        &mut harness,
        Point::new(heading.x + 2.0, heading.y + heading.height * 0.5),
        Point::new(heading.right() - 2.0, heading.y + heading.height * 0.5),
    );
    let heading_selected = harness
        .ui()
        .selection()
        .expect("heading selection should exist")
        .clone();
    assert!(
        heading_selected.text.contains("Capabilities"),
        "got {:?}",
        heading_selected.text
    );

    let last_bullet = node_bounds_containing(&mut harness, "cargo clippy --workspace");
    drag_between(
        &mut harness,
        Point::new(bullet.x + 2.0, bullet.y + 8.0),
        Point::new(last_bullet.right() + 20.0, last_bullet.y + last_bullet.height * 0.5),
    );
    let spanned = harness
        .ui()
        .selection()
        .expect("multi-block selection should exist")
        .clone();
    assert!(spanned.text.contains("Stopped"), "got {:?}", spanned.text);
    assert!(
        spanned.text.contains("Shared Packages / Roger Kit"),
        "got {:?}",
        spanned.text
    );
    assert!(
        spanned.text.contains("Why / Mental model:"),
        "got {:?}",
        spanned.text
    );
    assert!(
        spanned.text.contains("passed."),
        "dragging to end of last bullet should include it: {:?}",
        spanned.text
    );

    let card = frame(&mut harness)
        .ui_tree
        .find_by_test_id("active-deck-card")
        .expect("active deck card")
        .bounds;
    drag_between(
        &mut harness,
        Point::new(bullet.x + 2.0, bullet.y + 8.0),
        Point::new(last_bullet.x + 20.0, card.bottom() + 30.0),
    );
    let past_bottom = harness
        .ui()
        .selection()
        .expect("past-bottom selection should exist")
        .clone();
    assert!(
        past_bottom.text.contains("passed."),
        "dragging past card bottom should reach end of last bullet: {:?}",
        past_bottom.text
    );
    let title = frame(&mut harness)
        .ui_tree
        .find_by_test_id("card-title")
        .expect("card title")
        .bounds;
    let header_y = title.bottom() + 12.0;
    assert!(header_y < bullet.y);
    drag_between(
        &mut harness,
        Point::new(card.x + 180.0, header_y),
        Point::new(card.x + 300.0, header_y),
    );
    let grabbed = harness.ui().selected_text().unwrap_or_default();
    assert!(
        "Fix markdown callout alert reporting".contains(grabbed.as_str()),
        "dragging in the header must not select card prose: {grabbed:?}"
    );
}

#[test]
fn decision_card_question_is_selectable_at_its_own_bounds() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-dec".into(),
        title: "Export buffering".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec-1".into(),
        task_id: "task-dec".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Choose flush strategy".into(),
        question: "Should we flush after every batch or only on close?".into(),
        summary: "Flushing per batch lowers data loss risk during crashes.".into(),
        ..Default::default()
    }];
    let mut harness = harness(state);
    dispatch(&mut harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut harness);
    harness.take_effects();

    let question = node_bounds_containing(&mut harness, "Should we flush after every batch");
    let summary = node_bounds_containing(&mut harness, "Flushing per batch lowers");
    assert!(question.bottom() < summary.y);

    drag_between(
        &mut harness,
        Point::new(question.x + 2.0, question.y + question.height * 0.5),
        Point::new(question.x + 180.0, question.y + question.height * 0.5),
    );
    let selected = harness
        .ui()
        .selection()
        .expect("question selection should exist")
        .clone();
    assert!(
        selected.text.contains("Should we flush"),
        "got {:?}",
        selected.text
    );
    assert!(
        !selected.text.contains("lowers data loss"),
        "question drag must not snap to summary: {:?}",
        selected.text
    );
    assert!(
        selected.bounds.y >= question.y - 4.0 && selected.bounds.bottom() <= question.bottom() + 4.0,
        "highlight {:?} should stay within question {:?}",
        selected.bounds,
        question
    );
}

#[test]
fn navigating_between_review_cards_clears_selection_and_keeps_callout_chip_bounds_aligned() {
    let mut state = live();
    state.tasks = vec![
        OrchTask {
            id: "task-r1".into(),
            project_id: Some("ledger".into()),
            title: "First review card".into(),
            status: OrchTaskStatus::Completed,
            changed_code: true,
            latest_summary: "### Capabilities Added\n- **Shared Packages / Roger Kit** (Core Source)\n\n> [!TIP]\n> **Why / Mental model:** `Role::Alert` is for live errors.".into(),
            ..Default::default()
        },
        OrchTask {
            id: "task-r2".into(),
            project_id: Some("ledger".into()),
            title: "Second review card".into(),
            status: OrchTaskStatus::Completed,
            changed_code: true,
            latest_summary: "### Capabilities Added\n- **Shared Packages / Roger State** (Core Source)\n- **Shared Packages / Roger App** (Core Source)\n\n> [!TIP]\n> **Why / Mental model:** `TaskProgress` refreshes the live status.".into(),
            ..Default::default()
        },
    ];
    state.artifacts = vec![test_results("task-r1"), test_results("task-r2")];
    let mut harness = harness(state);
    dispatch(&mut harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut harness);
    harness.take_effects();

    let first_bullet = node_bounds_containing(&mut harness, "Shared Packages / Roger Kit");
    drag_between(
        &mut harness,
        Point::new(first_bullet.x + 2.0, first_bullet.y + first_bullet.height * 0.5),
        Point::new(first_bullet.x + 160.0, first_bullet.y + first_bullet.height * 0.5),
    );
    assert!(harness.ui().selection().is_some());

    dispatch(&mut harness, UiAction::NextDeckCard);
    frame(&mut harness);
    assert!(
        harness.ui().selection().is_none(),
        "switching cards must clear the previous card's selection"
    );
    harness
        .run_script_json(r#"[{ "op": "wait", "seconds": 0.6 }]"#)
        .expect("settle wait");

    let second_bullet = node_bounds_containing(&mut harness, "Shared Packages / Roger App");
    let tip_body = node_bounds_containing(&mut harness, "TaskProgress");
    assert!(second_bullet.bottom() < tip_body.y);

    drag_between(
        &mut harness,
        Point::new(second_bullet.x + 2.0, second_bullet.y + second_bullet.height * 0.5),
        Point::new(second_bullet.x + 170.0, second_bullet.y + second_bullet.height * 0.5),
    );
    let bullet_sel = harness
        .ui()
        .selection()
        .expect("second card bullet selection")
        .clone();
    assert!(
        bullet_sel.text.contains("Shared Packages"),
        "got {:?}",
        bullet_sel.text
    );
    assert!(
        !bullet_sel.text.contains("TaskProgress"),
        "bullet drag must not snap into tip callout: {:?}",
        bullet_sel.text
    );
    assert!(
        bullet_sel.bounds.y >= second_bullet.y - 4.0
            && bullet_sel.bounds.bottom() <= second_bullet.bottom() + 4.0,
        "highlight {:?} should stay within bullet {:?}",
        bullet_sel.bounds,
        second_bullet
    );

    drag_between(
        &mut harness,
        Point::new(tip_body.x + 2.0, tip_body.y + 8.0),
        Point::new(tip_body.x + 260.0, tip_body.y + 8.0),
    );
    let tip_sel = harness
        .ui()
        .selection()
        .expect("tip callout selection")
        .clone();
    assert!(
        tip_sel.text.contains("Why / Mental model:")
            && tip_sel.text.contains("TaskProgress"),
        "got {:?}",
        tip_sel.text
    );
    assert!(
        tip_sel.bounds.y >= tip_body.y - 4.0 && tip_sel.bounds.bottom() <= tip_body.bottom() + 4.0,
        "highlight {:?} should stay within tip body {:?}",
        tip_sel.bounds,
        tip_body
    );
}

#[test]
fn catch_up_card_text_is_selectable_at_its_own_bounds_without_chrome() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-cu".into(),
        title: "Proactive load balancing".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec-cu".into(),
        task_id: "task-cu".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Placement Scoring & Routing Modes".into(),
        question: "How should local and remote nodes be scored?".into(),
        summary: "Score nodes by slot ratios and headroom.".into(),
        ..Default::default()
    }];
    state.now_ms = 1_766_862_000_000;
    let since = state.now_ms - 3_600_000;
    state.features.cards.catch_up.entries.insert(
        "task-cu".into(),
        CardCatchUpEntry {
            open: true,
            loading: false,
            since_ms: Some(since),
            updated_since: true,
            content: Some(ThreadCatchUp {
                purpose: "Plan proactive load balancing across this Mac and paired worker nodes."
                    .into(),
                points: vec![
                    CatchUpPoint {
                        text: "Version 1 proposes scoring local and remote nodes together.".into(),
                    },
                    CatchUpPoint {
                        text: "It also covers queue draining and routing mode settings.".into(),
                    },
                ],
                generated_at: String::new(),
                model: Some("claude".into()),
                source: CatchUpSource::Model,
            }),
            requested_at_ms: None,
        },
    );

    let mut harness = harness(state);
    dispatch(&mut harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut harness);
    harness.take_effects();

    let header = node_bounds_containing(&mut harness, "Catch up");
    let last_seen = frame(&mut harness)
        .ui_tree
        .find_by_test_id("catch-up-last-seen")
        .expect("catch-up last seen")
        .bounds;
    let updated = frame(&mut harness)
        .ui_tree
        .find_by_test_id("catch-up-updated")
        .expect("catch-up updated")
        .bounds;
    let purpose = frame(&mut harness)
        .ui_tree
        .find_by_test_id("catch-up-purpose")
        .expect("catch-up purpose")
        .bounds;
    let first_point = node_bounds_containing(&mut harness, "Version 1 proposes scoring");
    let second_point = node_bounds_containing(&mut harness, "It also covers queue draining");
    let needs = frame(&mut harness)
        .ui_tree
        .find_by_test_id("catch-up-needs")
        .expect("catch-up needs")
        .bounds;

    for (label, bounds, expected) in [
        ("header", header, "Catch up"),
        ("last seen", last_seen, "Last seen"),
        ("updated", updated, "Updated since"),
        ("purpose", purpose, "Plan proactive load balancing"),
        ("point 1", first_point, "Version 1"),
        ("point 2", second_point, "queue draining"),
        ("needs", needs, "Needs your decision"),
    ] {
        drag_between(
            &mut harness,
            Point::new(bounds.x + 2.0, bounds.y + bounds.height * 0.5),
            Point::new(bounds.right() - 2.0, bounds.y + bounds.height * 0.5),
        );
        let sel = harness
            .ui()
            .selection()
            .unwrap_or_else(|| panic!("{label} should be selectable"))
            .clone();
        assert!(
            sel.text.contains(expected),
            "{label}: expected {:?} in {:?}",
            expected,
            sel.text
        );
        assert!(
            sel.bounds.y >= bounds.y - 4.0 && sel.bounds.bottom() <= bounds.bottom() + 4.0,
            "{label}: highlight {:?} should stay within {:?}",
            sel.bounds,
            bounds
        );
    }

    drag_between(
        &mut harness,
        Point::new(header.x + 2.0, header.y + header.height * 0.5),
        Point::new(needs.right() - 2.0, needs.y + needs.height * 0.5),
    );
    let spanned = harness
        .ui()
        .selection()
        .expect("multi-row catch-up selection")
        .clone();
    for expected in [
        "Catch up",
        "Last seen",
        "Plan proactive load balancing",
        "Version 1 proposes scoring",
        "It also covers queue draining",
        "Needs your decision",
    ] {
        assert!(
            spanned.text.contains(expected),
            "spanned selection missing {:?}: {:?}",
            expected,
            spanned.text
        );
    }
    for forbidden in ["·", "•", "Refresh"] {
        assert!(
            !spanned.text.contains(forbidden),
            "spanned selection must not include {:?}: {:?}",
            forbidden,
            spanned.text
        );
    }

    let refresh = frame(&mut harness)
        .ui_tree
        .find_by_test_id("catch-up-refresh")
        .expect("refresh button")
        .bounds;
    drag_between(
        &mut harness,
        Point::new(refresh.x + 4.0, refresh.y + refresh.height * 0.5),
        Point::new(refresh.right() - 4.0, refresh.y + refresh.height * 0.5),
    );
    assert!(
        harness.ui().selection().is_none(),
        "dragging over the Refresh button must not select its label"
    );
}

#[test]
fn card_eyebrows_and_unblocked_strip_are_selectable() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-unb".into(),
        title: "Wire worker placement".into(),
        blocked_by: vec![OrchTaskBlocker {
            require_merge: false,
            ended: None,
            task_id: "otask_prev".into(),
            title: "Add node metrics".into(),
            kind: "thread".into(),
            outcome: Some("merged".into()),
            created_at: String::new(),
            resolved_at: Some("2026-12-27T18:00:00Z".into()),
        }],
        block_note: Some("Resume once metrics land.".into()),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec-unb".into(),
        task_id: "task-unb".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Choose weight curve".into(),
        question: "Linear or quadratic penalty?".into(),
        summary: "Quadratic avoids overloading hot nodes.".into(),
        ..Default::default()
    }];
    let mut active_harness = harness(state);
    dispatch(&mut active_harness, UiAction::SetCanvasMode(CanvasMode::Cards));
    frame(&mut active_harness);
    active_harness.take_effects();

    let eyebrow = node_bounds_containing(&mut active_harness, "Mid-flight decision");
    drag_between(
        &mut active_harness,
        Point::new(eyebrow.x + 1.0, eyebrow.y + eyebrow.height * 0.5),
        Point::new(eyebrow.right() - 1.0, eyebrow.y + eyebrow.height * 0.5),
    );
    assert!(active_harness
        .ui()
        .selection()
        .expect("eyebrow selection")
        .text
        .contains("Mid-flight decision"));

    let unblocked = node_bounds_containing(&mut active_harness, "Unblocked.");
    drag_between(
        &mut active_harness,
        Point::new(unblocked.x + 1.0, unblocked.y + unblocked.height * 0.5),
        Point::new(unblocked.x + 140.0, unblocked.y + unblocked.height * 0.5),
    );
    assert!(active_harness
        .ui()
        .selection()
        .expect("unblocked selection")
        .text
        .contains("Unblocked."));

    let note = node_bounds_containing(&mut active_harness, "Resume once metrics land.");
    drag_between(
        &mut active_harness,
        Point::new(note.x + 1.0, note.y + note.height * 0.5),
        Point::new(note.right() - 1.0, note.y + note.height * 0.5),
    );
    assert!(active_harness
        .ui()
        .selection()
        .expect("unblocked note selection")
        .text
        .contains("Resume once metrics land."));
}

#[test]
fn decision_note_input_matches_flat_option_rows() {
    let shot_dir = std::env::var_os("ROGER_TEST_SHOT_DIR").map(std::path::PathBuf::from);
    let maybe_shot = |h: &mut Harness, name: &str| {
        if let Some(dir) = &shot_dir {
            std::fs::create_dir_all(dir).unwrap();
            h.shot_png(dir.join(format!("{name}.png"))).unwrap();
        }
    };

    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-d".into(),
        title: "Basket storage".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec-1".into(),
        task_id: "task-d".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Keep the basket".into(),
        question: "Where should the basket live?".into(),
        options: vec![
            OrchDecisionOption {
                id: "o1".into(),
                label: "localStorage".into(),
                description: Some("Survives closing the tab.".into()),
                recommended: true,
                terminal_command: None,
                routing: None,
            },
            OrchDecisionOption {
                id: "o2".into(),
                label: "sessionStorage".into(),
                description: Some("Clears when the tab closes.".into()),
                recommended: false,
                terminal_command: None,
                routing: None,
            },
        ],
        ..Default::default()
    }];

    let mut h = harness(state);
    dispatch(&mut h, UiAction::SetCanvasMode(CanvasMode::Cards));
    let f = frame(&mut h);
    let option = f
        .ui_tree
        .find_by_test_id("option-dec-1-o1")
        .expect("decision option row");
    let other = f
        .ui_tree
        .find_by_test_id("option-dec-1-other")
        .expect("something else option row");
    let dock = f
        .ui_tree
        .find_by_test_id("decision-note-dock")
        .expect("decision note dock");
    let send = f
        .ui_tree
        .find_by_test_id("note:dec-1-send")
        .expect("decision note send button");
    let attach = f
        .ui_tree
        .find_by_test_id("note:dec-1-attach")
        .expect("decision note attach button");

    assert!(option.bounds.x >= dock.bounds.x);
    assert!(option.bounds.x + option.bounds.width <= dock.bounds.x + dock.bounds.width);
    assert!(other.bounds.bottom() <= dock.bounds.y + 1.0);
    assert!(send.disabled);
    assert!(!attach.disabled);
    maybe_shot(&mut h, "decision-idle-dark");

    h.hover_test_id("note:dec-1").unwrap();
    frame(&mut h);
    maybe_shot(&mut h, "decision-hover-dark");

    click(&mut h, "note:dec-1");
    frame(&mut h);
    maybe_shot(&mut h, "decision-focus-dark");

    h.type_text("Prefer localStorage with a 7-day expiry.").unwrap();
    let f = frame(&mut h);
    let send = f
        .ui_tree
        .find_by_test_id("note:dec-1-send")
        .expect("decision note send button");
    assert!(!send.disabled);
    maybe_shot(&mut h, "decision-typed-dark");

    dispatch(&mut h, UiAction::SetTheme(ThemeMode::Light));
    frame(&mut h);
    maybe_shot(&mut h, "decision-typed-light");

    let mut plan_state = live();
    plan_state.tasks = vec![OrchTask {
        id: "task-q".into(),
        title: "Gift wrap".into(),
        ..Default::default()
    }];
    plan_state.decisions = vec![OrchDecision {
        id: "plan-q".into(),
        task_id: "task-q".into(),
        kind: "plan".into(),
        status: "pending".into(),
        title: "Gift wrap plan".into(),
        summary: "Add wrapping fee after discount.".into(),
        questions: vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "What should wrapping cost?".into(),
            section_heading: Some("Price".into()),
            options: vec![
                OrchDecisionOption {
                    id: "o1".into(),
                    label: "Two pounds".into(),
                    description: Some("Flat fee added at checkout.".into()),
                    recommended: true,
                    terminal_command: None,
                    routing: None,
                },
                OrchDecisionOption {
                    id: "o2".into(),
                    label: "Free".into(),
                    description: None,
                    recommended: false,
                    terminal_command: None,
                    routing: None,
                },
            ],
            allow_custom: true,
        }],
        ..Default::default()
    }];

    let mut ph = harness(plan_state);
    dispatch(&mut ph, UiAction::SetCanvasMode(CanvasMode::Cards));
    dispatch(&mut ph, UiAction::SetPlanStep(1));
    let f = frame(&mut ph);
    let option = f
        .ui_tree
        .find_by_test_id("option-plan-q-o1")
        .expect("plan decision option row");
    let other = f
        .ui_tree
        .find_by_test_id("option-plan-q-other")
        .expect("plan something else option row");
    let dock = f
        .ui_tree
        .find_by_test_id("plan-note-dock")
        .expect("plan note dock");
    let send = f
        .ui_tree
        .find_by_test_id("step-note:plan-q:q1-send")
        .expect("plan step note send button");

    assert!(option.bounds.x >= dock.bounds.x);
    assert!(option.bounds.x + option.bounds.width <= dock.bounds.x + dock.bounds.width);
    assert!(other.bounds.bottom() <= dock.bounds.y + 1.0);
    assert!(send.disabled);
    maybe_shot(&mut ph, "plan-decision-idle-dark");

    click(&mut ph, "step-note:plan-q:q1");
    ph.type_text("Include gift receipt too.").unwrap();
    let f = frame(&mut ph);
    let send = f
        .ui_tree
        .find_by_test_id("step-note:plan-q:q1-send")
        .expect("plan step note send button");
    assert!(!send.disabled);
}

#[test]
fn stopping_a_working_plan_side_chat_dispatches_cancel_and_clears_stop_button() {
    let mut harness = with_a_plan();
    let working_chat = OrchPlanSideChat {
        id: "ps-stuck".into(),
        decision_id: "plan-1".into(),
        task_id: "task-7".into(),
        status: "open".into(),
        title: "Add a flush".into(),
        highlight_text: "Add a flush".into(),
        working: true,
        ..Default::default()
    };
    harness
        .state_mut()
        .apply_orch_event(OrchEvent::PlanSideChatUpdated {
            side_chat: working_chat.clone(),
        });
    harness
        .state_mut()
        .apply_orch_event(OrchEvent::PlanSideChatProgress {
            task_id: "task-7".into(),
            decision_id: "plan-1".into(),
            chat_id: "ps-stuck".into(),
            activity: Some("Reading files…".into()),
            preview: String::new(),
        });
    dispatch(
        &mut harness,
        CardsAction::ShowSideChat {
            decision_id: "plan-1".into(),
            chat_id: Some("ps-stuck".into()),
        },
    );
    harness.take_effects();

    let field = roger_state::fields::chat_field(&StreamTarget::PlanSideChat {
        chat_id: "ps-stuck".into(),
    });
    let prefix = field.strip_suffix("-input").unwrap_or(&field);
    let stop_id = format!("{prefix}-stop");
    let send_id = format!("{prefix}-send");

    let before = frame(&mut harness);
    assert!(
        before.ui_tree.find_by_test_id(&stop_id).is_some(),
        "working plan side chat should show the stop button"
    );
    assert!(
        before.ui_tree.find_by_test_id(&send_id).is_none(),
        "send button should be replaced by stop while working"
    );

    click(&mut harness, &stop_id);

    let stop_cmd = harness
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command)
                if matches!(
                    *command,
                    ApiCommand::Plan(PlanCommand::StopSideChat {
                        ref decision_id,
                        ref chat_id,
                    }) if decision_id == "plan-1" && chat_id == "ps-stuck"
                ) =>
            {
                Some(*command)
            }
            _ => None,
        })
        .expect("clicking side-chat stop button dispatches PlanCommand::StopSideChat");

    assert!(harness
        .state()
        .plan_side_chat_progress("ps-stuck")
        .is_none());
    let after_click = frame(&mut harness);
    assert!(
        after_click.ui_tree.find_by_test_id(&stop_id).is_none(),
        "stop button should clear immediately on click"
    );
    assert!(
        after_click.ui_tree.find_by_test_id(&send_id).is_some(),
        "send button should return once stopped"
    );

    let mut stopped_chat = working_chat;
    stopped_chat.working = false;
    harness.state_mut().apply_response(
        &stop_cmd,
        ApiResponse::Plan(PlanReply::StopSideChat(Box::new(PlanSideChatResponse {
            side_chat: stopped_chat,
            artifact: None,
            decision: None,
        }))),
    );
    let after_reply = frame(&mut harness);
    assert!(after_reply.ui_tree.find_by_test_id(&stop_id).is_none());
    assert!(after_reply.ui_tree.find_by_test_id(&send_id).is_some());
}

fn task(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: title.into(),
        status,
        ..Default::default()
    }
}

fn pill(harness: &mut Harness, test_id: &str) -> Option<String> {
    frame(harness)
        .ui_tree
        .find_by_test_id(test_id)
        .and_then(|node| node.value.clone())
}

#[test]
fn chat_and_terminal_share_one_toggle_and_the_chats_sit_in_the_side_list() {
    let mut harness = opened();
    assert!(shown(&mut harness, "chat-pane-toggle"));
    assert!(!shown(&mut harness, "standalone-tabs"));
    assert!(shown(&mut harness, "standalone-tab-a"));
    assert!(shown(&mut harness, "standalone-tab-b"));
    assert!(shown(&mut harness, "standalone-new-tab"));
    shoot(&mut harness, "chat-side-list");

    click(&mut harness, "standalone-tab-b");
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("b")
    );

    click(&mut harness, "chat-pane-terminal");
    assert!(shown(&mut harness, "terminal-machine:local"));
    assert!(!shown(&mut harness, "standalone-tab-a"));
    click(&mut harness, "chat-pane-chat");
    assert!(shown(&mut harness, "standalone-tab-b"));
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("b")
    );
}

#[test]
fn a_chat_row_shows_the_state_of_the_thread_it_is_about() {
    let cases = [
        (OrchTaskStatus::Running, Some("Building")),
        (OrchTaskStatus::Testing, Some("Running")),
        (OrchTaskStatus::NeedsDecision, Some("Decision")),
        (OrchTaskStatus::Completed, Some("Done")),
        (OrchTaskStatus::Failed, None),
    ];
    for (status, expected) in cases {
        let mut state = live();
        state.tasks = vec![task("task-7", "Fix the export", status)];
        let mut harness = harness(state);
        dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
        assert_eq!(
            pill(&mut harness, "standalone-tab-a").as_deref(),
            expected,
            "{status:?}"
        );
        assert_eq!(pill(&mut harness, "standalone-tab-b"), None);
    }
}

#[test]
fn a_chat_waiting_on_a_decision_links_to_the_thread() {
    let mut state = live();
    state.tasks = vec![task("task-7", "Fix the export", OrchTaskStatus::NeedsDecision)];
    state.active_standalone_chat_id = Some("a".into());
    let mut harness = harness(state);
    dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
    assert!(shown(&mut harness, "standalone-decision-strip"));

    click(&mut harness, "standalone-decision-open");
    assert_eq!(harness.state().inspector_task_id, None);
    assert_eq!(harness.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(harness.state().selected_task_id.as_deref(), Some("task-7"));

    let mut quiet = live();
    quiet.tasks = vec![task("task-7", "Fix the export", OrchTaskStatus::Running)];
    let mut harness = self::harness(quiet);
    dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
    assert!(!shown(&mut harness, "standalone-decision-strip"));
}

fn listed_chats(harness: &mut Harness) -> Vec<&'static str> {
    let shown = frame(harness);
    let mut rows: Vec<(f32, &'static str)> = ["a", "b", "c", "z"]
        .into_iter()
        .filter_map(|id| {
            let row = shown
                .ui_tree
                .find_by_test_id(&format!("standalone-tab-{id}"))?;
            Some((row.bounds.y, id))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

fn selected_chat(harness: &mut Harness) -> Vec<&'static str> {
    let shown = frame(harness);
    ["a", "b", "c"]
        .into_iter()
        .filter(|id| {
            shown
                .ui_tree
                .find_by_test_id(&format!("standalone-tab-{id}"))
                .is_some_and(|row| row.selected)
        })
        .collect()
}

#[test]
fn chats_are_listed_by_last_activity_and_a_new_message_moves_its_chat_to_the_top() {
    let mut state = live();
    state.tasks = vec![task("task-7", "Fix the export", OrchTaskStatus::NeedsDecision)];
    state.standalone_chats.push(chat("c", "Plan the release", 3));
    for (id, updated_at) in [
        ("a", "2026-12-25T10:00:00.000000Z"),
        ("b", "2026-12-25T12:00:00.000000Z"),
        ("c", "2026-12-25T11:00:00.000000Z"),
        ("z", "2026-12-25T13:00:00.000000Z"),
    ] {
        let chat = state.standalone_chats.iter_mut().find(|c| c.id == id);
        chat.expect(id).updated_at = updated_at.into();
    }
    let mut harness = harness(state);
    dispatch(&mut harness, ChatsAction::SetStandaloneOpen(true));
    assert_eq!(listed_chats(&mut harness), ["b", "c", "a"]);
    assert_eq!(selected_chat(&mut harness), ["a"]);
    shoot(&mut harness, "chat-order-before");

    let mut saved = message("m3", "user", "And the header row?");
    saved.created_at = "2026-12-25T14:00:00.000000Z".into();
    let target = StreamTarget::StandaloneChat {
        chat_id: "a".into(),
    };
    harness.state_mut().apply_stream_event(
        &target,
        StreamEvent::UserMessage(serde_json::to_value(saved).expect("a message")),
    );
    assert_eq!(listed_chats(&mut harness), ["a", "b", "c"]);
    assert_eq!(selected_chat(&mut harness), ["a"]);
    shoot(&mut harness, "chat-order-after");

    let mut elsewhere = chat("c", "Plan the release", 3);
    elsewhere.updated_at = "2026-12-25T15:00:00.000000Z".into();
    harness
        .state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::StandaloneChatUpdated {
                side_chat: Box::new(elsewhere),
            },
        ));
    assert_eq!(listed_chats(&mut harness), ["c", "a", "b"]);
    assert_eq!(selected_chat(&mut harness), ["a"]);

    click(&mut harness, "standalone-archived");
    assert!(shown(&mut harness, "standalone-restore-z"));
    assert!(!shown(&mut harness, "standalone-restore-a"));
}

#[test]
fn a_narrow_window_collapses_the_side_panel_to_an_icon_strip() {
    let mut harness = opened();
    harness.set_viewport(Size::new(700.0, 860.0));
    assert!(shown(&mut harness, "chat-rail-strip"));
    assert!(!shown(&mut harness, "chat-rail"));
    assert!(shown(&mut harness, "chat-pane-chat"));
    assert!(!shown(&mut harness, "standalone-tab-b"));
    shoot(&mut harness, "chat-narrow-strip");

    click(&mut harness, "chat-rail-toggle");
    assert!(shown(&mut harness, "standalone-tab-b"));
    shoot(&mut harness, "chat-narrow-overlay");

    click(&mut harness, "standalone-tab-b");
    assert_eq!(
        harness.state().active_standalone_chat_id.as_deref(),
        Some("b")
    );
    assert!(!shown(&mut harness, "standalone-tab-b"));
}

#[test]
fn text_picked_in_a_plan_side_chat_quotes_back_into_its_composer() {
    let mut harness = with_a_plan();
    harness.set_viewport(Size::new(1440.0, 900.0));
    harness.state_mut().features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "ps-quote".into(),
        decision_id: "plan-1".into(),
        task_id: "task-7".into(),
        title: "Flush details".into(),
        highlight_text: "Add a flush before closing".into(),
        status: "open".into(),
        messages: vec![roger_protocol::OrchDecisionChatMessage {
            id: "pm-1".into(),
            role: "assistant".into(),
            content: "Flushing before close guarantees the final buffered chunk reaches disk.".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    harness
        .state_mut()
        .features
        .chats
        .active_plan_side_chat
        .insert("plan-1".into(), "ps-quote".into());
    frame(&mut harness);

    pick_words(&mut harness, "final buffered chunk");
    assert!(shown(&mut harness, "selection-toolbar"));
    assert!(shown(&mut harness, "selection-quote"));
    assert!(shown(&mut harness, "selection-define"));
    assert!(!shown(&mut harness, "selection-side-chat"));
    assert!(!shown(&mut harness, "selection-to-launcher"));
    shoot(&mut harness, "plan-side-chat-selection-popover");

    click(&mut harness, "selection-quote");
    frame(&mut harness);
    assert!(!shown(&mut harness, "selection-toolbar"));

    let target = StreamTarget::PlanSideChat {
        chat_id: "ps-quote".into(),
    };
    let draft_text = harness
        .state()
        .features
        .chats
        .drafts
        .get(&target.key())
        .cloned()
        .unwrap_or_default();
    assert!(draft_text.contains('“'), "expected quote chip in draft, got {draft_text:?}");
    assert!(draft_text.contains('”'), "expected closing quote in draft, got {draft_text:?}");

    let expected_field = roger_state::fields::chat_field(&target);
    let shown_frame = frame(&mut harness);
    assert!(shown_frame
        .ui_tree
        .find_by_test_id(&expected_field)
        .is_some_and(|node| node.focused));

    let jump = harness.state_mut().apply_action(
        ChatsAction::JumpToQuote {
            quote: draft_text.trim().to_string(),
            region: Some("card-passage:decision:plan-1".into()),
            decision_id: Some("plan-1".into()),
            artifact_id: None,
            heading: None,
        }
        .into(),
    );
    assert!(matches!(
        jump,
        Some(BackendEffect::Ui(UiCommand::ScrollToText { ref region, .. }))
            if region == "plan-side:ps-quote"
    ));

    let sent = harness.state_mut().apply_action(
        CardsAction::SendSideChat {
            decision_id: "plan-1".into(),
            chat_id: "ps-quote".into(),
        }
        .into(),
    );
    assert!(matches!(
        sent,
        Some(BackendEffect::Api(ref cmd))
            if matches!(
                cmd.as_ref(),
                ApiCommand::Plan(PlanCommand::SendSideChatMessage { body, .. })
                    if body.content.contains('“')
            )
    ));
}

#[test]
fn text_picked_in_an_artifact_side_chat_quotes_back_into_its_composer() {
    let mut harness = open_viewer();
    harness.set_viewport(Size::new(1440.0, 900.0));
    dispatch(
        &mut harness,
        UiAction::SelectInspectorTab(InspectorTab::Artifacts),
    );
    dispatch(&mut harness, ArtifactsAction::Open("spec-1".into()));
    harness.state_mut().features.chats.artifact_side_chats = vec![OrchArtifactSideChat {
        id: "as-quote".into(),
        artifact_id: "spec-1".into(),
        task_id: "task-7".into(),
        title: "Spec check".into(),
        status: "open".into(),
        messages: vec![roger_protocol::OrchArtifactSideChatMessage {
            id: "am-1".into(),
            role: "assistant".into(),
            content: "Consider splitting the retry queue into its own worker loop.".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    dispatch(
        &mut harness,
        ArtifactsAction::Document(roger_core::DocumentAction::SelectSideChat {
            artifact_id: "spec-1".into(),
            chat_id: "as-quote".into(),
        }),
    );
    frame(&mut harness);

    pick_words(&mut harness, "retry queue");
    assert!(shown(&mut harness, "selection-toolbar"));
    assert!(shown(&mut harness, "selection-quote"));
    assert!(shown(&mut harness, "selection-define"));
    assert!(!shown(&mut harness, "selection-side-chat"));
    assert!(!shown(&mut harness, "selection-to-launcher"));
    shoot(&mut harness, "artifact-side-chat-selection-popover");

    click(&mut harness, "selection-quote");
    frame(&mut harness);
    assert!(!shown(&mut harness, "selection-toolbar"));

    let target = StreamTarget::ArtifactSideChat {
        chat_id: "as-quote".into(),
    };
    let draft_text = harness
        .state()
        .features
        .chats
        .drafts
        .get(&target.key())
        .cloned()
        .unwrap_or_default();
    assert!(draft_text.contains('“'), "expected quote chip in draft, got {draft_text:?}");
    assert!(draft_text.contains('”'), "expected closing quote in draft, got {draft_text:?}");

    let expected_field = roger_state::fields::chat_field(&target);
    let shown_frame = frame(&mut harness);
    assert!(shown_frame
        .ui_tree
        .find_by_test_id(&expected_field)
        .is_some_and(|node| node.focused));

    let sent = harness.state_mut().apply_action(
        ArtifactsAction::Document(roger_core::DocumentAction::SendSideChat {
            artifact_id: "spec-1".into(),
            chat_id: "as-quote".into(),
        })
        .into(),
    );
    assert!(matches!(
        sent,
        Some(BackendEffect::Stream(ref cmd))
            if matches!(
                cmd.as_ref(),
                StreamCommand::ArtifactSideChat { body, .. } if body.content.contains('“')
            )
    ));
}
