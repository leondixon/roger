#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use base64::{engine::general_purpose::STANDARD, Engine as _};
use roger_core::{
    CanvasMode, NativeAction, ResolvedTokens, SettingsSection, Size, TextMeasurer, UiAction,
    ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const WIDE: Size = Size::new(1440.0, 900.0);
const NARROW: Size = Size::new(820.0, 900.0);
const PHONE: Size = Size::new(390.0, 844.0);
const NODE_ERROR: &str = "Claude Code needs Node.js to run. Open setup to fix it.";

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

fn mini() -> TerminalTarget {
    TerminalTarget::Worker {
        node_id: "mini".into(),
    }
}

fn worker() -> WorkerNodeView {
    WorkerNodeView {
        id: "mini".into(),
        name: "Mini".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        capabilities: WorkerCapabilities {
            supports_terminal: true,
            supports_tool_install: true,
            missing_tools: vec![ToolId::CargoNextest, ToolId::GithubCli],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn thread(status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: "t1".into(),
        project_id: Some("p1".into()),
        title: "Round till totals".into(),
        status,
        changed_code: true,
        branch: Some("roger/till-rounding".into()),
        base_branch: Some("main".into()),
        latest_summary: "Totals are rounded once, at the end of the sale.".into(),
        ..Default::default()
    }
}

fn held() -> OrchTask {
    let blocker = json!({
        "code": "checks_unavailable",
        "summary": "Held",
        "base_branch": "main",
        "checks": {
            "state": "unavailable",
            "reason": "cargo nextest is not installed on Mini.",
            "missing_tool": { "tool": "cargo-nextest", "node_id": "mini", "machine": "Mini" }
        }
    });
    OrchTask {
        merge_blocker: Some(serde_json::from_value(blocker).unwrap()),
        ..thread(OrchTaskStatus::ReadyToShip)
    }
}

fn stopped() -> OrchTask {
    OrchTask {
        error: Some(NODE_ERROR.into()),
        ..thread(OrchTaskStatus::Failed)
    }
}

fn app(task: OrchTask, worker: WorkerNodeView) -> TestHarness<impl ViewRenderer> {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ..Default::default()
    }];
    state.workers = vec![worker];
    state.tasks = vec![task];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.take_effects();
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(WIDE);
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        let path = format!("{folder}/{name}.png");
        run(app, json!([{ "op": "shot", "path": path }]));
    }
}

fn runs(effects: Vec<BackendEffect>) -> Vec<RunCommand> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Run(run) => Some(run),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn install_card(state: TerminalCardStatus, action_state: ActionState) -> TerminalCard {
    let then = vec![AfterInstall::RunMergeAgain {
        task_id: "t1".into(),
    }];
    TerminalCard {
        id: "tc1".into(),
        target: mini(),
        machine_name: "Mini".into(),
        title: Some("Install cargo nextest".into()),
        reason: "Install cargo nextest".into(),
        command: Some("roger-backend tools install cargo-nextest".into()),
        source_task_id: Some("t1".into()),
        origin: TerminalCardOrigin::Agent,
        state,
        action: Some(Box::new(TerminalAction::InstallTool {
            tool: ToolId::CargoNextest,
            install: ToolInstall {
                tools: vec![ToolId::CargoNextest],
                sign_in: false,
            },
            then,
        })),
        action_state: Some(action_state),
        action_terminal_id: Some("term1".into()),
        ..Default::default()
    }
}

fn running(action_state: ActionState) -> TerminalCard {
    let live = TerminalCardStatus::Live {
        terminal_id: "term1".into(),
    };
    install_card(live, action_state)
}

fn failed() -> TerminalCard {
    let ended = TerminalCardStatus::Ended {
        reason: TerminalEndReason::Exited,
        exit_code: Some(4),
    };
    install_card(ended, ActionState::Failed { exit_code: Some(4) })
}

fn publish(app: &mut TestHarness<impl ViewRenderer>, card: Option<TerminalCard>) {
    let update = TerminalCardUpdate {
        card_id: "tc1".into(),
        card: card.map(Box::new),
    };
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::TerminalCardUpdated { update },
        ));
}

fn print(app: &mut TestHarness<impl ViewRenderer>, text: &str) {
    app.state_mut()
        .apply_server_event(ServerEvent::TerminalOutput {
            id: "term1".into(),
            data_b64: STANDARD.encode(text),
        });
}

fn press_install(app: &mut TestHarness<impl ViewRenderer>, id: &str) -> RunCommand {
    run(app, json!([{ "op": "click", "test_id": id }]));
    let sent = runs(app.take_effects());
    assert_eq!(sent.len(), 1, "{sent:?}");
    sent.into_iter().next().unwrap()
}

#[test]
fn a_held_merge_installs_the_missing_tool_in_a_panel_beside_the_card() {
    let mut app = app(held(), worker());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-install", "label_contains": "Install cargo nextest" },
            { "op": "assert_node", "test_id": "review-retry-merge" },
            { "op": "assert_node", "test_id": "review-merge-anyway" },
            { "op": "assert_node", "test_id": "review-cancel-blocker" }
        ]),
    );
    shot(&mut app, "offer");

    let shortcut = app.state().card_primary_action().unwrap();
    let command = press_install(&mut app, "review-install");
    let RunCommand::InstallMachineTool { machine, tool, body } = &command else {
        panic!("{command:?}");
    };
    assert_eq!((machine.as_str(), *tool), ("mini", ToolId::CargoNextest));
    let again = AfterInstall::RunMergeAgain {
        task_id: "t1".into(),
    };
    assert_eq!(body.then, Some(again));
    let mut replay = app.state().clone();
    assert!(replay.apply_action(shortcut).is_none(), "⌘1 is the same install");

    let card = running(ActionState::Running);
    app.state_mut().apply_response(
        &command.clone().into(),
        ApiResponse::Run(RunReply::InstallMachineTool(Box::new(card))),
    );
    print(&mut app, "Downloading cargo-nextest 0.9.155\r\nChecking its SHA-256\r\n");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "action-panel" },
            { "op": "assert_node", "test_id": "action-tab-tc1", "label_contains": "Install cargo nextest" },
            { "op": "assert_node", "test_id": "action-panel-status", "label_contains": "Running on Mini" },
            { "op": "assert_node", "test_id": "review-install-note", "label_contains": "Installing cargo nextest on Mini" },
            { "op": "assert_absent", "test_id": "review-retry-merge" }
        ]),
    );
    assert_eq!(app.state().deck_cards().len(), 1, "the terminal is not a second card");
    for (name, size) in [("wide", WIDE), ("narrow", NARROW), ("phone", PHONE)] {
        app.set_viewport(size);
        if name == "phone" {
            run(&mut app, json!([{ "op": "click", "test_id": "compact-tab-cards" }]));
        }
        run(&mut app, json!([{ "op": "assert_node", "test_id": "action-panel" }]));
        shot(&mut app, name);
    }
    app.set_viewport(WIDE);

    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "action-panel-close" },
            { "op": "assert_absent", "test_id": "action-panel" }
        ]),
    );
    assert_eq!(runs(app.take_effects()), vec![], "closing the panel stops nothing");
    publish(&mut app, Some(running(ActionState::NeedsPassword)));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-install-note", "label_contains": "Needs your password" },
            { "op": "click", "test_id": "review-show-terminal" },
            { "op": "assert_node", "test_id": "action-tab-tc1", "label_contains": "Needs your password" }
        ]),
    );
    shot(&mut app, "password");

    publish(&mut app, Some(failed()));
    print(&mut app, "error: no network\r\n");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-install", "label_contains": "Try again" },
            { "op": "assert_node", "test_id": "review-install-note", "label_contains": "exit code 4" },
            { "op": "assert_node", "test_id": "terminal-screen:term1" },
            { "op": "assert_node", "test_id": "action-retry" }
        ]),
    );
    shot(&mut app, "failed");

    publish(&mut app, Some(running(ActionState::Succeeded)));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "action-tab-tc1", "label_contains": "Done" }]),
    );
    publish(&mut app, None);
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "action-panel" }]),
    );
}

#[test]
fn a_machine_that_cannot_install_says_what_to_do() {
    let mut old = worker();
    old.capabilities.supports_tool_install = false;
    let mut offline = worker();
    offline.status = WorkerNodeStatus::Offline;
    for (node, wanted) in [
        (old, "Update Mini to install from here"),
        (offline, "Mini is offline"),
    ] {
        let mut app = app(held(), node);
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "review-install-note", "label_contains": wanted },
                { "op": "assert_absent", "test_id": "review-install" },
                { "op": "assert_node", "test_id": "review-retry-merge" }
            ]),
        );
    }

    let mut closed = worker();
    closed.capabilities.supports_terminal = false;
    let mut app = app(held(), closed);
    shot(&mut app, "terminals-off");
    let action = app.click_test_id("review-copy-command").unwrap().unwrap();
    let copied = "roger-backend tools install cargo-nextest".to_string();
    assert_eq!(action, UiAction::Native(NativeAction::CopyText(copied)));
}

#[test]
fn a_thread_stopped_by_missing_node_offers_the_install_where_it_ran() {
    for node in [None, Some("mini")] {
        let task = OrchTask {
            node_id: node.map(str::to_string),
            ..stopped()
        };
        let mut app = app(task, worker());
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "failed-install", "label_contains": "Install Node.js" },
                { "op": "assert_node", "test_id": "failed-retry" },
                { "op": "assert_absent", "test_id": "failed-open-setup" }
            ]),
        );
        shot(&mut app, "thread-failed");
        let shortcut = app.state().card_primary_action().unwrap();
        let sent = app.state_mut().apply_action(shortcut).unwrap();
        let sent = runs(vec![sent]);
        let [RunCommand::InstallMachineTool { machine, tool, body }] = sent.as_slice() else {
            panic!("{sent:?}");
        };
        assert_eq!((machine.as_str(), *tool), (node.unwrap_or("local"), ToolId::Node));
        assert!(matches!(body.then, Some(AfterInstall::RetryThread { .. })));
    }
}

#[test]
fn a_signed_out_worker_offers_the_sign_in_there() {
    let task = OrchTask {
        node_id: Some("mini".into()),
        error: Some("Claude Code is signed out. Open setup to fix it.".into()),
        ..stopped()
    };
    let mut app = app(task, worker());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "failed-install", "label_contains": "Sign in to Claude Code" },
            { "op": "assert_absent", "test_id": "failed-open-setup" }
        ]),
    );
    let RunCommand::InstallMachineTool { machine, body, .. } = press_install(&mut app, "failed-install") else {
        panic!("the button should sign in");
    };
    assert!(machine == "mini" && body.sign_in_only);
}

#[test]
fn worker_settings_list_missing_tools_and_install_them_in_the_terminal_section() {
    let mut app = app(held(), worker());
    app.state_mut().this_machine.hub = true;
    app.state_mut().this_machine.role = roger_protocol::MachineRole::Hub;
    app.state_mut()
        .apply_action(UiAction::OpenSettings(SettingsSection::Workers));
    app.state_mut()
        .features
        .settings
        .draft
        .expanded_workers
        .insert("mini".into());
    app.take_effects();
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "worker-missing-tools-mini" },
            { "op": "assert_node", "test_id": "worker-mini-cargo-nextest-install" },
            { "op": "scroll", "test_id": "hub-status", "dy": 1700.0 }
        ]),
    );
    shot(&mut app, "settings");
    let command = press_install(&mut app, "worker-mini-github-cli-install");
    let mut card = running(ActionState::Running);
    card.source_task_id = None;
    app.state_mut().apply_response(
        &command.into(),
        ApiResponse::Run(RunReply::InstallMachineTool(Box::new(card))),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "terminal-head:tc1" }]),
    );
}
