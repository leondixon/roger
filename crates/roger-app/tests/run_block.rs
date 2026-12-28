#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{CanvasMode, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::logic::threads::thread_context::{ReplyCard, ReplyTurnEntry};
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const BLOCKS: &str = "Check it:\n\n```bash\ngit status\n```\n\n```python\nprint(1)\n```";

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
    state.chat = Some(Chat {
        id: "chat_main".into(),
        ..Default::default()
    });
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        run(app, json!([{ "op": "shot", "path": format!("{folder}/{name}.png") }]));
    }
}

fn created(app: &mut TestHarness<impl ViewRenderer>) -> Vec<CreateTerminalCardReq> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Run(RunCommand::CreateTerminalCard { body }) => Some(body),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn with_reply() -> AppState {
    let mut state = live();
    state.features.cards.reply_cards = vec![ReplyCard {
        id: "r1".into(),
        turns: vec![ReplyTurnEntry {
            id: "t1".into(),
            prompt_text: "```bash\nrm -rf /tmp/mine\n```".into(),
            reply_content: BLOCKS.into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    state
}

fn with_decision_on_worker(supports_block_run: bool) -> AppState {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_1".into(),
        title: "Export".into(),
        status: OrchTaskStatus::NeedsDecision,
        node_id: Some("omarchy".into()),
        ..Default::default()
    }];
    state.workers = vec![WorkerNodeView {
        id: "omarchy".into(),
        name: "Omarchy".into(),
        capabilities: WorkerCapabilities {
            supports_block_run,
            ..Default::default()
        },
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "odec_1".into(),
        task_id: "otask_1".into(),
        kind: "decision".into(),
        title: "Run the check?".into(),
        question: "Run the check?".into(),
        summary: BLOCKS.into(),
        status: "pending".into(),
        ..Default::default()
    }];
    state
}

const REPLY_RUN: &str = "run:reply-t1/1";
const DECISION_RUN: &str = "run:decision-summary-odec_1/1";
const DECISION_MACHINE: &str = "run-machine:decision-summary-odec_1/1";

#[test]
fn a_reply_bash_block_runs_once_and_other_blocks_offer_nothing() {
    let mut app = harness(with_reply());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": REPLY_RUN },
            { "op": "assert_absent", "test_id": "run:reply-t1/2" },
            { "op": "assert_absent", "test_id": "run-machine:reply-t1/1" }
        ]),
    );
    shot(&mut app, "run-reply");
    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": REPLY_RUN },
            { "op": "click", "test_id": REPLY_RUN }
        ]),
    );
    let sent = created(&mut app);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].target, TerminalTarget::Local);
    let block = sent[0].block.as_ref().unwrap();
    assert_eq!(block.code, "git status");
    assert_eq!(block.origin.card_id, "reply:r1");
}

#[test]
fn a_thread_on_a_worker_can_run_a_block_there() {
    let mut app = harness(with_decision_on_worker(true));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": DECISION_RUN },
            { "op": "click", "test_id": DECISION_MACHINE }
        ]),
    );
    shot(&mut app, "run-machine-menu");
    app.take_effects();
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "run-worker:decision-summary-odec_1/1" }]),
    );
    let sent = created(&mut app);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].target,
        TerminalTarget::Worker {
            node_id: "omarchy".into()
        }
    );
}

#[test]
fn an_out_of_date_worker_is_listed_but_not_runnable() {
    let mut app = harness(with_decision_on_worker(false));
    run(
        &mut app,
        json!([{ "op": "click", "test_id": DECISION_MACHINE }]),
    );
    app.take_effects();
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "run-worker:decision-summary-odec_1/1" }]),
    );
    assert!(created(&mut app).is_empty());
}

#[test]
fn a_chat_transcript_block_has_no_run_button() {
    let mut state = live();
    state.standalone_chats = vec![serde_json::from_value(json!({
        "id": "schat_1",
        "title": "Check",
        "status": "open",
        "messages": [{ "id": "sm1", "role": "assistant", "content": BLOCKS }]
    }))
    .unwrap()];
    state.active_standalone_chat_id = Some("schat_1".into());
    state.features.chats.standalone_open = true;
    let mut app = harness(state);
    let frame = app.render_frame().unwrap();
    let tree = format!("{:?}", frame.ui_tree);
    assert!(tree.contains("git status"));
    assert!(!tree.contains("run:"));
}

#[test]
fn the_terminal_tab_shows_a_blocks_folder_and_source() {
    let mut state = live();
    state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tcard-1".into(),
        machine_name: "This Mac".into(),
        target: TerminalTarget::Local,
        origin: TerminalCardOrigin::User,
        reason: "Run a code block".into(),
        source_title: Some("Nightly export".into()),
        folder: Some("/tmp/orchard".into()),
        block: Some(Box::new(BlockRun {
            code: "git status\ngit log".into(),
            lang: "bash".into(),
            delivery: BlockDelivery::Paste,
            origin: BlockOrigin::default(),
        })),
        state: TerminalCardStatus::Live {
            terminal_id: "term_1".into(),
        },
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-chat" },
            { "op": "click", "test_id": "chat-pane-terminal" },
            { "op": "click", "test_id": "terminal-tab:tcard-1" },
            { "op": "assert_node", "test_id": "terminal-card-frame:tcard-1" }
        ]),
    );
    shot(&mut app, "run-terminal-card");
    let tree = format!("{:?}", app.render_frame().unwrap().ui_tree);
    for text in [
        "git status",
        "From: Nightly export",
        "Folder: /tmp/orchard",
        "Press Enter in the terminal to run it.",
    ] {
        assert!(tree.contains(text), "missing {text}");
    }
    assert!(!tree.contains("run:terminal-card-block"));
}
