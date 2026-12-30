#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ArtifactStageAction, CanvasMode, InspectorAction, InspectorTab, NativeAction, ResolvedTokens,
    ReviewAction, Role, RunToTestAction, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::features::cards::ExplainerStatus;
use roger_state::{AppState, ApiError, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

type Sent = (String, Option<Value>);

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
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        default_use_worktree: true,
        ..Default::default()
    }];
    state.chat = Some(Chat {
        id: "chat_main".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    });
    state
}

fn task() -> OrchTask {
    OrchTask {
        id: "t1".into(),
        project_id: Some("p1".into()),
        ticket_number: 7,
        title: "Round till totals".into(),
        status: OrchTaskStatus::Completed,
        changed_code: true,
        branch: Some("roger/till-rounding".into()),
        worktree_path: Some("/tmp/orchard/till".into()),
        base_branch: Some("main".into()),
        latest_summary: "Totals are rounded **once**, at the end of the sale.\n\n- `round_total` keeps two places\n- Refunds use the same path".into(),
        ..Default::default()
    }
}

fn changes() -> Value {
    json!({
        "available": true,
        "files": [
            { "path": "src/till/round.rs", "status": "M", "additions": 14, "deletions": 3 },
            { "path": "src/till/refund.rs", "status": "M", "additions": 4, "deletions": 1 }
        ]
    })
}

fn no_changes() -> Value {
    json!({ "available": true, "files": [] })
}

fn settle(state: &mut AppState, first: Option<BackendEffect>, diff: &Value) {
    let mut effects: Vec<BackendEffect> = first.into_iter().chain(state.take_effects()).collect();
    while let Some(effect) = effects.pop() {
        let commands = match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        };
        for command in commands {
            let request = command.request();
            if request.path.ends_with("/diff") {
                let reply = command.decode(diff.clone()).unwrap();
                state.apply_response(&command, reply);
            } else if request.path.ends_with("/merge-check") {
                let task = state.task_by_id("t1").unwrap();
                let reply = command.decode(json!({ "task": task })).unwrap();
                state.apply_response(&command, reply);
            }
        }
        effects.extend(state.take_effects());
    }
}

fn showing_in(mut state: AppState, task: OrchTask, diff: Value) -> AppState {
    state.tasks = vec![task];
    let first = state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    settle(&mut state, first, &diff);
    state
}

fn showing(task: OrchTask, diff: Value) -> AppState {
    showing_in(live(), task, diff)
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn run_tree(app: &mut TestHarness<impl ViewRenderer>) -> String {
    let summary = app.run_script_json(r#"[{ "op": "dump_tree" }]"#).unwrap();
    summary.final_tree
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

fn commands(effects: Vec<BackendEffect>) -> Vec<Sent> {
    effects
        .into_iter()
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .filter(|command| command.request().mutating)
        .map(|command| (command.key(), command.request().body))
        .collect()
}

fn apply(state: &mut AppState, action: UiAction) -> Vec<BackendEffect> {
    let mut effects: Vec<BackendEffect> = state.apply_action(action).into_iter().collect();
    effects.extend(state.take_effects());
    effects
}

fn click(app: &mut TestHarness<impl ViewRenderer>, id: &str) -> Vec<BackendEffect> {
    let mut replay = app.state().clone();
    match app.click_test_id(id).unwrap() {
        Some(action) => apply(&mut replay, action),
        None => Vec::new(),
    }
}

fn press(app: &mut TestHarness<impl ViewRenderer>, id: &str) -> Vec<Sent> {
    commands(click(app, id))
}

fn pressed_on(state: &AppState, id: &str) -> Vec<Sent> {
    press(&mut harness(state.clone()), id)
}

fn post(path: &str, body: Option<Value>) -> Vec<Sent> {
    vec![(format!("POST /api/orchestrator/tasks/t1/{path}"), body)]
}

fn blocked(task_state: AppState, blocker: Value) -> AppState {
    let mut state = task_state;
    let effect = state.apply_action(
        ReviewAction::Merge {
            task_id: "t1".into(),
            choice: roger_core::MergeChoice::Default,
        }
        .into(),
    );
    let Some(BackendEffect::Api(command)) = effect else {
        panic!("merging sends a command");
    };
    state.apply_failure(
        &command,
        &ApiError {
            message: "Merge paused".into(),
            status: Some(409),
            data: json!({ "blocker": blocker }),
        },
    );
    settle(&mut state, None, &changes());
    state
}

#[test]
fn merge_sends_a_plain_merge_for_the_thread_on_the_card() {
    let mut app = harness(showing(task(), changes()));
    shots(&mut app, "review-ready");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merge to main" },
            { "op": "assert_node", "test_id": "review-title", "label_contains": "Round till totals" },
            { "op": "assert_node", "test_id": "review-status", "label_contains": "+18 · -4 · 2 files" },
            { "op": "assert_absent", "test_id": "review-ship-now" }
        ]),
    );
    assert_eq!(press(&mut app, "task-merge-t1"), post("merge", None));
    shots(&mut app, "review-merging");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merging…" }]),
    );
    assert_eq!(press(&mut app, "task-merge-t1"), vec![]);
    assert_eq!(press(&mut app, "deck-dismiss"), vec![]);
}

#[test]
fn a_finished_merge_clears_the_card_and_says_so_once() {
    let mut state = showing(task(), changes());
    let effects = apply(&mut state, UiAction::MergeTask("t1".into()));
    let BackendEffect::Api(command) = &effects[0] else {
        panic!("merging sends a command");
    };
    let mut merged = task();
    merged.merged_at = Some("2026-01-05T10:00:00Z".into());
    let reply = command
        .decode(json!({ "task": merged, "merge": { "base_branch": "main", "merged": true } }))
        .unwrap();
    state.apply_response(command, reply);
    assert!(state.deck_cards().is_empty());
    assert_eq!(state.features.shell.toasts.len(), 1);
}

#[test]
fn ship_now_merges_while_the_checks_still_run() {
    let mut testing = task();
    testing.status = OrchTaskStatus::Testing;
    let state = showing(testing, changes());
    let mut app = harness(state.clone());
    shots(&mut app, "review-testing");
    assert_eq!(
        press(&mut app, "review-ship-now"),
        post("merge", Some(json!({ "ship_now": true })))
    );
    assert_eq!(pressed_on(&state, "task-merge-t1"), post("merge", None));
}

#[test]
fn a_dirty_checkout_is_only_touched_the_way_the_button_says() {
    let state = blocked(
        showing(task(), changes()),
        json!({
            "code": "dirty_primary",
            "summary": "Primary checkout has uncommitted changes",
            "primary_branch": "main",
            "base_branch": "main",
            "files": [
                { "path": "README.md", "status": "M" },
                { "path": "a.txt", "status": "??" },
                { "path": "b.txt", "status": "??" },
                { "path": "c.txt", "status": "??" },
                { "path": "d.txt", "status": "??" },
                { "path": "e.txt", "status": "??" }
            ],
            "suggested_strategies": ["stash_and_merge", "commit_wip_and_merge"]
        }),
    );
    let mut app = harness(state.clone());
    shots(&mut app, "review-blocked-dirty");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-blocker", "label_contains": "Uncommitted changes on main" },
            { "op": "assert_node", "test_id": "review-more-files", "label_contains": "+1 more" },
            { "op": "click", "test_id": "review-more-files" },
            { "op": "assert_absent", "test_id": "review-more-files" },
            { "op": "assert_absent", "test_id": "review-resolve-merge" }
        ]),
    );
    let strategy = |name: &str| post("merge", Some(json!({ "strategy": name })));
    assert_eq!(
        pressed_on(&state, "review-stash-merge"),
        strategy("stash_and_merge")
    );
    assert_eq!(
        pressed_on(&state, "review-commit-wip"),
        strategy("commit_wip_and_merge")
    );
    assert_eq!(
        pressed_on(&state, "review-retry-merge"),
        post("merge", None)
    );
    let cancel = vec![("DELETE /api/orchestrator/tasks/t1/merge".to_string(), None)];
    assert_eq!(pressed_on(&state, "review-cancel-blocker"), cancel);
    assert_eq!(pressed_on(&state, "review-dismiss-blocker"), cancel);
}

#[test]
fn conflicts_go_to_the_agent_or_are_fixed_by_hand() {
    let state = blocked(
        showing(task(), changes()),
        json!({
            "code": "merge_conflict",
            "summary": "Conflicts",
            "base_branch": "main",
            "files": [{ "path": "src/till/round.rs", "status": "UU" }]
        }),
    );
    let resolve = |after: &str| {
        post(
            "merge",
            Some(json!({
                "strategy": "rebase_in_thread",
                "after_resolve": after,
                "conflict_files": ["src/till/round.rs"]
            })),
        )
    };
    let mut app = harness(state.clone());
    let frame = app.render_frame().unwrap();
    let blocker = frame.ui_tree.find_by_test_id("review-blocker").unwrap();
    assert_eq!(blocker.role, Role::Status);
    assert!(
        !frame.ui_tree.nodes.iter().any(|node| {
            node.role == Role::Alert
                && !node
                    .test_id
                    .as_deref()
                    .unwrap_or_default()
                    .starts_with("toast")
        }),
        "merge conflict recovery bar must not render as an alert"
    );
    shots(&mut app, "review-blocked-conflicts");
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "task-merge-t1" },
            { "op": "assert_absent", "test_id": "review-cancel-blocker" }
        ]),
    );
    assert_eq!(pressed_on(&state, "review-resolve-merge"), resolve("merge"));
    assert_eq!(pressed_on(&state, "review-resolve-review"), resolve("review"));

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "review-fix-manually" },
            { "op": "assert_node", "test_id": "review-worktree-path", "label_contains": "/tmp/orchard/till" }
        ]),
    );
    shots(&mut app, "review-blocked-by-hand");
    let manual = app.state().clone();
    assert_eq!(
        pressed_on(&manual, "review-check-again"),
        post("merge-check", Some(json!({ "recheck": true })))
    );
    let copied = click(&mut harness(manual.clone()), "review-copy-path");
    assert!(copied.iter().any(|effect| matches!(
        effect,
        BackendEffect::Native(NativeAction::CopyText(path)) if path == "/tmp/orchard/till"
    )));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "review-fix-back" },
            { "op": "assert_node", "test_id": "review-resolve-merge" }
        ]),
    );
}

fn failed_check() -> Value {
    json!({
        "state": "failed",
        "head_sha": "1111111",
        "base_sha": "2222222",
        "crates": ["till-core", "till-views"],
        "failed_tests": [
            "till-core rounding::keeps_two_places",
            "till-core rounding::refunds_match",
            "till-views receipt::shows_the_total"
        ],
        "failed_total": 9
    })
}

fn blocked_by_checks(code: &str, checks: Value) -> AppState {
    let blocker = json!({ "code": code, "summary": "Held", "base_branch": "main", "checks": checks });
    let mut held = task();
    held.status = OrchTaskStatus::ReadyToShip;
    blocked(showing(held, changes()), blocker)
}

#[test]
fn failed_tests_hold_the_merge_until_fixed_or_confirmed() {
    let state = blocked_by_checks("checks_failed", failed_check());
    let mut app = harness(state.clone());
    shots(&mut app, "review-tests-failed");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-blocker", "label_contains": "Tests failed: 9 in 2 crates" },
            { "op": "assert_absent", "test_id": "task-merge-t1" },
            { "op": "assert_absent", "test_id": "review-resolve-merge" }
        ]),
    );
    let tree = run_tree(&mut app);
    assert!(tree.contains("till-core rounding::refunds_match"), "{tree}");
    assert!(tree.contains("+6 more"), "{tree}");
    let fix = post("merge", Some(json!({ "strategy": "fix_checks" })));
    assert_eq!(pressed_on(&state, "review-fix-checks"), fix);
    let primary = state.review_primary_action("t1").unwrap();
    assert_eq!(commands(apply(&mut state.clone(), primary)), fix);
    assert_eq!(pressed_on(&state, "review-retry-merge"), post("merge", None));

    let confirm = ReviewAction::Merge {
        task_id: "t1".into(),
        choice: roger_core::MergeChoice::MergeAnyway,
    };
    assert_eq!(commands(apply(&mut state.clone(), confirm.into())), vec![]);
    assert_eq!(press(&mut app, "review-merge-anyway"), vec![]);
    shots(&mut app, "review-merge-anyway");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-merge-anyway-dialog", "label_contains": "without passing tests?" },
            { "op": "assert_absent", "test_id": "review-fix-checks" }
        ]),
    );
    let asking = app.state().clone();
    assert_eq!(
        pressed_on(&asking, "review-merge-anyway-confirm"),
        post("merge", Some(json!({ "override_checks": true })))
    );
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "review-merge-anyway-cancel" },
            { "op": "assert_absent", "test_id": "review-merge-anyway-dialog" },
            { "op": "assert_node", "test_id": "review-fix-checks" }
        ]),
    );
}

#[test]
fn a_build_that_failed_shows_its_output_and_tests_that_could_not_run_say_why() {
    let built = json!({ "state": "failed", "output_tail": "error[E0308]: mismatched types\n" });
    let mut app = harness(blocked_by_checks("checks_failed", built));
    shots(&mut app, "review-tests-no-build");
    assert!(run_tree(&mut app).contains("mismatched types"));

    let reason = "cargo-nextest is not installed";
    let state = blocked_by_checks(
        "checks_unavailable",
        json!({ "state": "unavailable", "reason": reason }),
    );
    let mut app = harness(state.clone());
    shots(&mut app, "review-tests-unavailable");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-blocker", "label_contains": "Tests could not run" },
            { "op": "assert_node", "test_id": "review-merge-anyway" },
            { "op": "assert_absent", "test_id": "review-fix-checks" }
        ]),
    );
    assert!(run_tree(&mut app).contains(reason));
    assert_eq!(pressed_on(&state, "review-retry-merge"), post("merge", None));
}

#[test]
fn a_merge_being_tested_says_so_and_can_be_cancelled() {
    let mut testing = task();
    testing.status = OrchTaskStatus::Shipping;
    testing.merge_queued = true;
    testing.merge_check = Some(MergeCheck {
        crates: vec!["till-core".into(), "till-views".into()],
        ..Default::default()
    });
    let mut state = showing(testing.clone(), changes());
    let first = state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Activity,
    });
    settle(&mut state, first, &changes());
    let mut app = harness(state);
    shots(&mut app, "inspector-testing-before-merge");
    let tree = run_tree(&mut app);
    assert!(tree.contains("Testing 2 crates before merging into main"), "{tree}");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "inspector-cancel-merge" }]),
    );
}

#[test]
fn a_missing_worktree_can_only_be_dismissed() {
    let state = blocked(
        showing(task(), changes()),
        json!({ "code": "worktree_missing", "summary": "The worktree was removed" }),
    );
    let mut app = harness(state);
    shots(&mut app, "review-blocked-missing");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "review-retry-merge" }]),
    );
    assert_eq!(
        press(&mut app, "review-dismiss-missing"),
        post("accept", None)
    );
}

#[test]
fn a_failed_push_is_retried_or_left_for_later() {
    let mut failed = task();
    failed.merge_push_error = Some("! [rejected] main -> main (fetch first)".into());
    let state = showing(failed, changes());
    let mut app = harness(state.clone());
    let frame = app.render_frame().unwrap();
    let recovery = frame
        .ui_tree
        .find_by_test_id("review-push-recovery")
        .unwrap();
    assert_eq!(recovery.role, Role::Status);
    assert!(
        !frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.role == Role::Alert),
        "push recovery bar must not render as an alert"
    );
    shots(&mut app, "review-push-failed");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-kind", "label_contains": "Push failed" },
            { "op": "assert_node", "test_id": "review-push-recovery", "value_contains": "fetch first" }
        ]),
    );
    let retry = post("merge", Some(json!({ "strategy": "retry_push" })));
    assert_eq!(pressed_on(&state, "review-bar-retry-push"), retry);
    assert_eq!(pressed_on(&state, "review-retry-push"), retry);
    let dismiss = post("accept", None);
    assert_eq!(pressed_on(&state, "review-bar-dismiss-push"), dismiss);
    assert_eq!(pressed_on(&state, "deck-dismiss"), dismiss);
}

#[test]
fn closing_without_merging_asks_first() {
    let state = showing(task(), changes());
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "review-close-confirm" }]),
    );
    assert_eq!(press(&mut app, "deck-dismiss"), vec![]);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-close-confirm", "value_contains": "Nothing is merged into main" },
            { "op": "assert_focus", "test_id": "review-close-cancel" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "review-close-confirm" },
            { "op": "click", "test_id": "deck-dismiss" },
            { "op": "click", "test_id": "review-close-cancel" },
            { "op": "assert_absent", "test_id": "review-close-confirm" },
            { "op": "click", "test_id": "deck-dismiss" }
        ]),
    );
    shots(&mut app, "review-close-confirm");
    let asking = app.state().clone();
    assert_eq!(
        pressed_on(&asking, "review-close-keep"),
        post("accept", Some(json!({ "close_unmerged": true })))
    );
    assert_eq!(
        pressed_on(&asking, "review-close-delete"),
        vec![("DELETE /api/orchestrator/tasks/t1".to_string(), None)]
    );
}

#[test]
fn a_deleted_thread_is_named_by_its_title_though_it_is_gone() {
    let mut state = showing(task(), changes());
    apply(&mut state, ReviewAction::AskClose("t1".into()).into());
    let effects = apply(&mut state, ReviewAction::Delete("t1".into()).into());
    let BackendEffect::Api(command) = &effects[0] else {
        panic!("deleting sends a command");
    };
    let reply = command.decode(json!({ "id": "t1", "ok": true })).unwrap();
    state.apply_orch_event(
        serde_json::from_value(json!({ "kind": "task_deleted", "task_id": "t1" })).unwrap(),
    );
    state.apply_response(command, reply);
    assert_eq!(
        state.features.shell.toasts[0].message,
        "Deleted “Round till totals” and its branch"
    );
}

#[test]
fn a_thread_of_a_removed_repo_never_shows_the_repo_id() {
    let mut orphan = task();
    orphan.project_id = Some("proj-397cfb23".into());
    orphan.ticket_number = 24;
    let mut app = harness(showing(orphan, changes()));
    let tree = run_tree(&mut app);
    assert!(tree.contains("Round till totals"));
    assert!(!tree.contains("proj-397cfb23"), "{tree}");
    assert!(!tree.contains("R-24"), "{tree}");
}

#[test]
fn nothing_is_deleted_or_closed_unasked() {
    let mut state = showing(task(), changes());
    for action in [
        ReviewAction::Delete("t1".into()),
        ReviewAction::CloseUnmerged("t1".into()),
    ] {
        assert_eq!(commands(apply(&mut state, action.into())), vec![]);
    }
}

#[test]
fn a_thread_that_changed_nothing_is_accepted_or_followed_up() {
    let state = showing(task(), no_changes());
    let mut app = harness(state.clone());
    shots(&mut app, "review-no-changes");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-accept", "label_contains": "Accept" },
            { "op": "assert_node", "test_id": "review-followup", "label_contains": "Follow up" },
            { "op": "assert_absent", "test_id": "deck-dismiss" },
            { "op": "click", "test_id": "review-followup" },
            { "op": "assert_focus", "test_id": "composer:review:t1" },
            { "op": "type_text", "text": "Try it with a refund" },
            { "op": "assert_node", "test_id": "review-followup", "label_contains": "Send follow-up" }
        ]),
    );
    assert_eq!(pressed_on(&state, "review-accept"), post("accept", None));
    let sent = press(&mut app, "review-followup");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "POST /api/orchestrator/tasks/t1/send");
    assert_eq!(sent[0].1.as_ref().unwrap()["content"], "Try it with a refund");
}

#[test]
fn a_thread_without_a_worktree_is_approved_not_merged() {
    let mut untracked = task();
    untracked.worktree_path = None;
    untracked.branch = None;
    let mut app = harness(showing(untracked, changes()));
    shots(&mut app, "review-untracked");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-status", "label_contains": "merging by hand" },
            { "op": "assert_node", "test_id": "review-approve", "label_contains": "Approve & Done" },
            { "op": "assert_absent", "test_id": "task-merge-t1" }
        ]),
    );
    assert_eq!(press(&mut app, "review-approve"), post("accept", None));
}

#[test]
fn a_failed_follow_up_keeps_the_text_on_the_card() {
    let mut app = harness(showing(task(), changes()));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "composer:review:t1" },
            { "op": "type_text", "text": "Round half up" }
        ]),
    );
    let effects = click(&mut app, "composer:review:t1-send");
    let BackendEffect::Api(command) = &effects[0] else {
        panic!("sending sends a command");
    };
    let mut state = app.state().clone();
    state.apply_failure(command, &ApiError::local("the thread is busy"));
    assert_eq!(state.field_text("composer:review:t1"), "Round half up");
    assert!(state.features.inspector.drafts.values().all(String::is_empty));
}

fn audited() -> AppState {
    let mut audit = task();
    audit.changed_code = true;
    audit.title = "Audit: till rounding".into();
    audit.suggested_actions = vec![
        OrchSuggestedAction {
            id: "a1".into(),
            label: "Plan the refund fix".into(),
            description: Some("Refunds round twice".into()),
            prompt: "Round refunds once.".into(),
            kind: "plan".into(),
            ..Default::default()
        },
        OrchSuggestedAction {
            id: "a2".into(),
            label: "Run the till tests".into(),
            prompt: "Run the till tests.".into(),
            kind: "run".into(),
            ..Default::default()
        },
    ];
    showing(audit, no_changes())
}

#[test]
fn picked_work_starts_as_its_own_threads_and_then_closes_the_card() {
    let mut app = harness(audited());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-kind", "label_contains": "Research" },
            { "op": "click", "test_id": "audit-select-all" },
            { "op": "assert_node", "test_id": "audit-selection-hint", "label_contains": "2 of 2 selected" },
            { "op": "assert_node", "test_id": "audit-start-thread", "label_contains": "Start 2 threads" }
        ]),
    );
    shots(&mut app, "review-read-only");
    let mut state = app.state().clone();
    let effects = apply(&mut state, ReviewAction::StartThreads("t1".into()).into());
    let [BackendEffect::Batch(started)] = effects.as_slice() else {
        panic!("both threads are asked for at once: {effects:?}");
    };
    let titles: Vec<Value> = started
        .iter()
        .map(|command| command.request().body.unwrap()["title"].clone())
        .collect();
    assert_eq!(titles, [json!("Plan the refund fix"), json!("Run the till tests")]);
    let click = press(&mut app, "audit-start-thread");
    assert_eq!(click.len(), 2);
    assert!(click
        .iter()
        .all(|(key, _)| key == "POST /api/orchestrator/tasks/t1/spawn-followup"));

    for command in started {
        let reply = command
            .decode(json!({ "id": "t2", "title": "Started" }))
            .unwrap();
        state.apply_response(command, reply);
    }
    assert_eq!(commands(state.take_effects()), post("accept", None));
}

#[test]
fn a_thread_that_did_not_start_keeps_the_card_and_says_why() {
    let mut state = audited();
    apply(
        &mut state,
        ReviewAction::ToggleSuggestion {
            task_id: "t1".into(),
            action_id: "a1".into(),
        }
        .into(),
    );
    let effects = apply(&mut state, ReviewAction::StartThreads("t1".into()).into());
    let [BackendEffect::Batch(started)] = effects.as_slice() else {
        panic!("the thread is asked for: {effects:?}");
    };
    state.apply_failure(&started[0], &ApiError::local("no worker is free"));
    assert_eq!(commands(state.take_effects()), vec![]);
    let mut app = harness(state);
    shots(&mut app, "review-start-failed");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "audit-action-a1", "checked": true },
            { "op": "assert_node", "test_id": "audit-start-thread", "label_contains": "Start Plan Thread" }
        ]),
    );
}

#[test]
fn done_closes_a_read_only_card_and_a_repo_can_be_picked() {
    let state = audited();
    assert_eq!(pressed_on(&state, "deck-dismiss"), post("accept", None));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "audit-target-repo-chip" },
            { "op": "click", "test_id": "audit-target-repo-opt-none" },
            { "op": "assert_node", "test_id": "audit-target-repo-chip", "label_contains": "No repo (Research)" }
        ]),
    );
}

#[test]
fn a_touched_domain_filters_the_diff_to_its_files() {
    let mut state = live();
    state.repo_indexes = vec![ProjectRepoIndex {
        project_id: "p1".into(),
        domains: vec![RepoDomainNode {
            id: "till".into(),
            label: "Till".into(),
            layer: "core".into(),
            summary: "Sales and refunds".into(),
            globs: vec!["src/till/**".into()],
            ..Default::default()
        }],
        ..Default::default()
    }];
    let mut diff = changes();
    diff["files"].as_array_mut().unwrap().push(
        json!({ "path": "docs/tills.md", "status": "M", "additions": 1, "deletions": 0 }),
    );
    let mut app = harness(showing_in(state, task(), diff));
    shots(&mut app, "review-domains");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-domain-till", "label_contains": "Till" },
            { "op": "click", "test_id": "review-domain-till" }
        ]),
    );
    let tooltip = &app.state().touched_domains("t1")[0].tooltip;
    assert!(
        tooltip.ends_with("Click to filter diff to this domain"),
        "{tooltip}"
    );
    assert_eq!(app.state().inspector_task_id.as_deref(), Some("t1"));
    assert_eq!(app.state().inspector_tab, InspectorTab::Diff);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "diff-filter-bar", "label_contains": "Filtered to Till · 2 of 3 files" },
            { "op": "assert_node", "test_id": "diff-file-0" },
            { "op": "assert_node", "test_id": "diff-file-1" },
            { "op": "assert_absent", "test_id": "diff-copy-2" }
        ]),
    );
    shots(&mut app, "review-domain-diff");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "diff-filter-clear" },
            { "op": "assert_absent", "test_id": "diff-filter-bar" },
            { "op": "assert_node", "test_id": "diff-file-2" }
        ]),
    );
}

#[test]
fn review_card_strips_domains_and_subdomains_section_while_keeping_domain_pills() {
    let mut state = live();
    state.repo_indexes = vec![ProjectRepoIndex {
        project_id: "p1".into(),
        domains: vec![RepoDomainNode {
            id: "till".into(),
            label: "Till".into(),
            layer: "core".into(),
            summary: "Sales and refunds".into(),
            globs: vec!["src/till/**".into()],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.artifacts = with_test_results().artifacts;
    let mut review_task = task();
    review_task.latest_summary = [
        "### Capabilities Added",
        "- Updated till totals for refund receipts.",
        "",
        "### Domains & Subdomains",
        "- **Core / Till** (Refunds) — Redundant domain bullet.",
        "",
        "> [!TIP]",
        "> **Why / Mental model:** Refunds adjust the net total directly.",
        "",
        "- `cargo test`: passed.",
    ]
    .join("\n");

    let mut app = harness(showing_in(state, review_task, changes()));
    let rendered = app.dump_tree().expect("tree");
    assert!(
        !rendered.contains("Domains & Subdomains"),
        "expected redundant heading to be stripped:\n{rendered}"
    );
    assert!(
        !rendered.contains("Redundant domain bullet"),
        "expected redundant domain bullet to be stripped:\n{rendered}"
    );
    assert!(rendered.contains("Updated till totals for refund receipts."));
    assert!(rendered.contains("Refunds adjust the net total directly."));
    assert!(rendered.contains("cargo test"));

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-domain-till", "label_contains": "Till" },
            { "op": "assert_absent", "test_id": "review-raw-toggle" }
        ]),
    );
}

#[test]
fn review_card_strips_verification_bullets_when_test_pills_shown_and_keeps_caveats() {
    let mut state = live();
    state.artifacts.push(OrchArtifact {
        id: "art1".into(),
        task_id: "t1".into(),
        kind: "test_results".into(),
        title: "Workspace checks".into(),
        content: Some(
            json!({
                "command": "cargo nextest run -p roger-app",
                "cases": [
                    { "name": "clippy", "status": "passed" },
                    { "name": "review_card", "status": "passed" },
                    { "name": "live_oauth", "status": "skipped" }
                ]
            })
            .to_string(),
        ),
        ..Default::default()
    });
    let mut review_task = task();
    review_task.latest_summary = [
        "### Capabilities Added",
        "- Updated till totals for refund receipts.",
        "",
        "### Verification",
        "- `cargo clippy --workspace --all-targets -- -D warnings`: passed (0 warnings)",
        "- `scripts/lint-comments.py`: passed",
        "- `cargo nextest run -p roger-app`: 42 passed, 0 failed",
        "- Could not verify native macOS menu visually in headless mode.",
        "",
        "> [!TIP]",
        "> **Why / Mental model:** Refunds adjust the net total directly.",
    ]
    .join("\n");

    let mut app = harness(showing_in(state, review_task, changes()));
    let rendered = app.dump_tree().expect("tree");
    assert!(
        !rendered.contains("cargo clippy"),
        "expected routine clippy verification bullet to be stripped:\n{rendered}"
    );
    assert!(
        !rendered.contains("lint-comments.py"),
        "expected routine lint verification bullet to be stripped:\n{rendered}"
    );
    assert!(
        !rendered.contains("42 passed"),
        "expected routine nextest verification bullet to be stripped:\n{rendered}"
    );
    assert!(
        rendered.contains("Could not verify native macOS menu visually in headless mode."),
        "expected verification caveat bullet to stay visible:\n{rendered}"
    );
    assert!(rendered.contains("Updated till totals for refund receipts."));
    assert!(rendered.contains("Refunds adjust the net total directly."));

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "review-checks-strip" },
            {
                "op": "assert_node",
                "test_id": "review-test-results-art1",
                "label_contains": "2 passed, 1 skipped"
            },
            { "op": "assert_absent", "test_id": "review-raw-toggle" }
        ]),
    );
}

#[test]
fn review_card_keeps_verification_bullets_when_no_check_pills_exist() {
    let mut review_task = task();
    review_task.latest_summary = [
        "### Capabilities Added",
        "- Updated till totals for refund receipts.",
        "",
        "### Verification",
        "- `cargo clippy --workspace --all-targets -- -D warnings`: passed",
    ]
    .join("\n");

    let mut app = harness(showing(review_task, no_changes()));
    let rendered = app.dump_tree().expect("tree");
    assert!(
        rendered.contains("cargo clippy"),
        "expected verification bullet to stay when no check pills exist:\n{rendered}"
    );

    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "review-checks-strip" }
        ]),
    );
}

#[test]
fn read_only_mode_sends_nothing() {
    let mut state = live();
    state.read_only = true;
    let mut app = harness(showing_in(state, task(), changes()));
    assert_eq!(press(&mut app, "task-merge-t1"), vec![]);
}

#[test]
fn the_card_says_when_the_changes_are_loading_or_could_not_be_read() {
    let mut state = live();
    state.tasks = vec![task()];
    let effects = apply(&mut state, UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state.clone());
    shots(&mut app, "review-loading");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merge to main" }]),
    );
    assert_eq!(press(&mut app, "task-merge-t1"), vec![]);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merging…" }]),
    );
    let waiting = app.state().clone();

    let diff = effects
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) if command.request().path.ends_with("/diff") => {
                Some(command)
            }
            _ => None,
        })
        .expect("the card reads the changes");
    let mut read = waiting.clone();
    let reply = diff.decode(changes()).unwrap();
    read.apply_response(&diff, reply);
    assert_eq!(commands(read.take_effects()).last(), post("merge", None).last());

    let mut failed = state;
    failed.apply_failure(&diff, &ApiError::local("git is locked"));
    assert_eq!(failed.status_toast, None);
    let mut app = harness(failed);
    shots(&mut app, "review-diff-failed");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merge to main" }]),
    );
}

fn command_to(state: &mut AppState, command: impl Into<ApiCommand>, reply: Value) {
    let command = command.into();
    let reply = command.decode(reply).unwrap();
    state.apply_response(&command, reply);
}

fn target(id: &str, command: &str, trusted: bool) -> Value {
    json!({ "id": id, "label": id, "command": command, "source": "project", "trusted": trusted })
}

fn with_targets(targets: Value, active_run: Value) -> AppState {
    let mut state = showing(task(), changes());
    command_to(
        &mut state,
        RunCommand::Targets {
            task_id: "t1".into(),
        },
        json!({ "task_id": "t1", "targets": targets, "active_run": active_run }),
    );
    state.take_effects();
    state
}

fn test_run(status: &str, exit_code: Value) -> Value {
    json!({
        "id": "run1", "task_id": "t1", "terminal_id": "term1", "target_id": "dev",
        "label": "dev", "command": "pnpm dev", "cwd": "/tmp/orchard/till", "source": "project",
        "status": status, "exit_code": exit_code, "detected_url": "http://localhost:4321/"
    })
}

fn started_body(command: &str, remember: bool) -> Value {
    json!({
        "target_id": "dev", "command": command, "label": "dev", "source": "project",
        "remember_for_project": remember
    })
}

fn start_failure(state: &mut AppState) {
    let start = RunCommand::Start {
        task_id: "t1".into(),
        body: StartTaskTestRunBody::default(),
    };
    state.apply_failure(&start.into(), &ApiError::local("port 4321 is taken"));
}

#[test]
fn a_card_with_a_repo_reads_its_run_commands() {
    let mut state = live();
    state.tasks = vec![task()];
    let effects = apply(&mut state, UiAction::SetCanvasMode(CanvasMode::Cards));
    let asked = effects
        .into_iter()
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .any(|command| command.key() == "GET /api/orchestrator/tasks/t1/run-targets");
    assert!(asked);
}

#[test]
fn a_trusted_run_command_starts_at_once() {
    let state = with_targets(json!([target("dev", "pnpm dev", true)]), Value::Null);
    let mut app = harness(state.clone());
    shots(&mut app, "review-run-ready");
    assert_eq!(
        pressed_on(&state, "card-run-test"),
        post("run-test", Some(started_body("pnpm dev", false)))
    );
}

#[test]
fn an_untrusted_run_command_is_shown_before_it_runs() {
    let mut state = with_targets(json!([target("dev", "pnpm dev", false)]), Value::Null);
    let mut app = harness(state.clone());
    let chosen = click(&mut app, "card-run-test");
    assert!(commands(chosen).is_empty());

    let choose = RunToTestAction::Choose {
        task_id: "t1".into(),
        target_id: "dev".into(),
    };
    assert!(apply(&mut state, choose.into()).is_empty());
    let mut app = harness(state.clone());
    shots(&mut app, "review-run-confirm");
    let field = "run-command:t1";
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": field, "value_contains": "pnpm dev" }]),
    );
    assert_eq!(
        press(&mut app, "card-run-now"),
        post("run-test", Some(started_body("pnpm dev", false)))
    );

    apply(
        &mut state,
        UiAction::InputChanged {
            id: field.into(),
            text: "  pnpm dev --host  ".into(),
        },
    );
    let remember = RunToTestAction::ToggleRemember("t1".into());
    apply(&mut state, remember.into());
    assert_eq!(
        pressed_on(&state, "card-run-now"),
        post("run-test", Some(started_body("pnpm dev --host", true)))
    );

    let cancelled = {
        let mut state = state.clone();
        let mut app = harness(state.clone());
        let sent = click(&mut app, "card-run-cancel");
        assert!(sent.is_empty(), "cancel must send nothing: {sent:?}");
        apply(&mut state, RunToTestAction::Cancel("t1".into()).into());
        state
    };
    run(
        &mut harness(cancelled),
        json!([{ "op": "assert_absent", "test_id": "card-run-confirm" }]),
    );

    apply(
        &mut state,
        UiAction::InputChanged {
            id: field.into(),
            text: "   ".into(),
        },
    );
    let confirm = RunToTestAction::Confirm("t1".into());
    assert!(commands(apply(&mut state, confirm.into())).is_empty());
}

#[test]
fn a_run_that_cannot_start_says_why_and_can_be_retried() {
    let mut state = with_targets(json!([target("dev", "pnpm dev", true)]), Value::Null);
    let choose = RunToTestAction::Choose {
        task_id: "t1".into(),
        target_id: "dev".into(),
    };
    apply(&mut state, choose.into());
    start_failure(&mut state);
    assert_eq!(state.status_toast, None);
    let mut app = harness(state.clone());
    shots(&mut app, "review-run-failed");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "card-run-error", "value_contains": "port 4321 is taken" }]),
    );
    assert_eq!(
        pressed_on(&state, "card-run-retry"),
        post("run-test", Some(started_body("pnpm dev", false)))
    );
    let dismiss = RunToTestAction::DismissError("t1".into());
    assert!(pressed_on(&state, "card-run-error-dismiss").is_empty());
    apply(&mut state, dismiss.into());
    run(
        &mut harness(state),
        json!([{ "op": "assert_absent", "test_id": "card-run-error" }]),
    );
}

#[test]
fn a_running_command_shows_its_logs_and_can_be_restarted_or_stopped() {
    let state = with_targets(
        json!([target("dev", "pnpm dev", true)]),
        test_run("running", Value::Null),
    );
    let mut app = harness(state.clone());
    shots(&mut app, "review-run-running");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-run-status", "label_contains": "Running" },
            { "op": "assert_absent", "test_id": "card-run-dismiss" }
        ]),
    );
    let logs = harness(state.clone()).click_test_id("card-run-logs").unwrap();
    assert_eq!(
        logs,
        Some(UiAction::OpenInspector {
            task_id: "t1".into(),
            tab: InspectorTab::Run
        })
    );
    assert_eq!(
        pressed_on(&state, "card-run-restart"),
        post(
            "run-test",
            Some(json!({
                "target_id": "dev", "command": "pnpm dev", "label": "dev",
                "url": "http://localhost:4321/", "source": "project",
                "remember_for_project": false
            }))
        )
    );
    assert_eq!(
        pressed_on(&state, "card-run-stop"),
        vec![(
            "DELETE /api/orchestrator/tasks/t1/run-test/run1".to_string(),
            None
        )]
    );
    let url = harness(state).click_test_id("card-run-url").unwrap();
    assert_eq!(
        url,
        Some(UiAction::Native(NativeAction::OpenExternal(
            "http://localhost:4321/".into()
        )))
    );
}

#[test]
fn a_finished_command_can_be_dismissed() {
    let mut state = with_targets(
        json!([target("dev", "pnpm dev", true)]),
        test_run("running", Value::Null),
    );
    let session = state.features.terminal.sessions.get_mut("term1").unwrap();
    session.exited = true;
    session.exit_code = Some(1);
    let mut app = harness(state.clone());
    shots(&mut app, "review-run-exited");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-run-status", "label_contains": "Exited 1" },
            { "op": "assert_absent", "test_id": "card-run-stop" }
        ]),
    );
    assert_eq!(
        pressed_on(&state, "card-run-dismiss"),
        vec![(
            "DELETE /api/orchestrator/tasks/t1/run-test/run1".to_string(),
            None
        )]
    );
    apply(&mut state, RunToTestAction::Dismiss("t1".into()).into());
    let stop = RunCommand::Stop {
        task_id: "t1".into(),
        run_id: Some("run1".into()),
    };
    state.apply_failure(&stop.into(), &ApiError::local("already gone"));
    assert_eq!(state.status_toast, None);
    run(
        &mut harness(state),
        json!([{ "op": "assert_absent", "test_id": "card-run-strip" }]),
    );
}

#[test]
fn each_of_several_run_commands_can_be_chosen() {
    let state = with_targets(
        json!([
            target("dev", "pnpm dev", true),
            target("e2e", "pnpm e2e", true)
        ]),
        Value::Null,
    );
    let mut app = harness(state);
    app.click_test_id("card-run-choose").unwrap();
    shots(&mut app, "review-run-menu");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "card-run-target-e2e", "label_contains": "e2e" }]),
    );
    assert_eq!(
        press(&mut app, "card-run-target-e2e"),
        post(
            "run-test",
            Some(json!({
                "target_id": "e2e", "command": "pnpm e2e", "label": "e2e", "source": "project",
                "remember_for_project": false
            }))
        )
    );
}

fn artifact(id: &str, kind: &str, title: &str) -> OrchArtifact {
    OrchArtifact {
        id: id.into(),
        task_id: "t1".into(),
        kind: kind.into(),
        title: title.into(),
        created_at: "2026-10-01T10:00:00Z".into(),
        ..Default::default()
    }
}

fn explainer_post() -> Vec<Sent> {
    post("explainer/generate", None)
}

#[test]
fn an_explainer_video_is_generated_only_when_asked() {
    let mut state = audited();
    let mut app = harness(state.clone());
    shots(&mut app, "review-explainer-offer");
    assert_eq!(pressed_on(&state, "explainer-generate"), explainer_post());

    let generate = ArtifactStageAction::GenerateExplainer("t1".into());
    let sent = apply(&mut state, generate.clone().into());
    assert_eq!(commands(sent), explainer_post());
    assert!(apply(&mut state, generate.into()).is_empty());
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "explainer-queued", "label_contains": "Explainer queued" },
            { "op": "assert_absent", "test_id": "explainer-generate" }
        ]),
    );

    let command = TaskCommand::GenerateExplainer {
        task_id: "t1".into(),
    };
    state.apply_failure(&command.into(), &ApiError::local("no renderer"));
    assert_eq!(state.status_toast, None);
    let mut app = harness(state.clone());
    shots(&mut app, "review-explainer-failed");
    assert_eq!(pressed_on(&state, "explainer-retry"), explainer_post());
}

#[test]
fn a_video_is_played_instead_of_offering_another() {
    let mut state = audited();
    state.artifacts = vec![artifact("v1", "video", "Rounding walkthrough")];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    shots(&mut app, "review-artifacts-video");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "explainer-generate" }]),
    );
    let open = app.click_test_id("artifact-pill-v1").unwrap();
    assert_eq!(
        open,
        Some(InspectorAction::ShowArtifact("v1".into()).into())
    );
}

#[test]
fn a_code_thread_opens_its_diff_impact_and_guide() {
    let mut state = showing(task(), changes());
    command_to(
        &mut state,
        ReviewCommand::Guide {
            task_id: "t1".into(),
        },
        json!({
            "available": true,
            "review": { "state": "ranked", "hunks": [
                { "id": "h1", "path": "a.rs", "verdict": "review" },
                { "id": "h2", "path": "a.rs", "verdict": "review" }
            ] }
        }),
    );
    let mut app = harness(state.clone());
    shots(&mut app, "review-artifacts-diff");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "stage-diff", "label_contains": "Diff +18 -4" },
            { "op": "assert_node", "test_id": "stage-review-guide", "label_contains": "Review guide 2" },
            { "op": "assert_absent", "test_id": "explainer-generate" }
        ]),
    );
    for (id, tab) in [
        ("stage-diff", InspectorTab::Diff),
        ("stage-impact", InspectorTab::Impact),
        ("stage-review-guide", InspectorTab::ReviewGuide),
    ] {
        let open = harness(state.clone()).click_test_id(id).unwrap();
        let task_id = "t1".to_string();
        assert_eq!(open, Some(UiAction::OpenInspector { task_id, tab }));
    }
}

#[test]
fn a_failed_plan_explainer_is_retried_for_that_plan() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        status: OrchTaskStatus::NeedsDecision,
        changed_code: false,
        ..task()
    }];
    state.decisions = vec![OrchDecision {
        id: "d1".into(),
        task_id: "t1".into(),
        kind: "plan".into(),
        title: "Plan the refund fix".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    state.features.cards.explainers_by_decision.insert(
        "d1".into(),
        ExplainerStatus {
            status: "failed".into(),
            reason: Some("no renderer".into()),
            artifact_id: None,
        },
    );
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state.clone());
    shots(&mut app, "plan-explainer-failed");
    assert_eq!(
        pressed_on(&state, "explainer-retry"),
        vec![(
            "POST /api/orchestrator/decisions/d1/explainer/retry".to_string(),
            None
        )]
    );

    let retry = ArtifactStageAction::RetryPlanExplainer("d1".into());
    apply(&mut state, retry.into());
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "explainer-queued", "label_contains": "Explainer queued" }]),
    );
    state.features.cards.explainers_by_decision.insert(
        "d1".into(),
        ExplainerStatus {
            status: "generating".into(),
            ..Default::default()
        },
    );
    let mut app = harness(state);
    shots(&mut app, "plan-explainer-generating");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "explainer-generating", "label_contains": "Generating explainer" },
            { "op": "assert_absent", "test_id": "explainer-retry" }
        ]),
    );
}

#[test]
fn a_plan_shows_its_other_artifacts_under_the_document_only() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        status: OrchTaskStatus::NeedsDecision,
        changed_code: false,
        ..task()
    }];
    state.decisions = vec![OrchDecision {
        id: "d1".into(),
        task_id: "t1".into(),
        kind: "plan".into(),
        title: "Plan the refund fix".into(),
        status: "pending".into(),
        questions: vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "Apply to gift receipts?".into(),
            section_heading: None,
            options: vec![OrchDecisionOption {
                id: "yes".into(),
                label: "Yes".into(),
                description: None,
                recommended: true,
                terminal_command: None,
                routing: None,
            }],
            allow_custom: true,
        }],
        ..Default::default()
    }];
    let spec = OrchArtifact {
        content: Some("# Refunds".into()),
        decision_id: Some("d1".into()),
        ..artifact("s1", "spec", "Refund plan")
    };
    let survey = OrchArtifact {
        decision_id: Some("d1".into()),
        ..artifact("r1", "report", "Till survey")
    };
    state.artifacts = vec![spec, survey];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state.clone());
    shots(&mut app, "plan-artifacts");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-pill-s1" }]),
    );
    let open = app.click_test_id("artifact-pill-r1").unwrap();
    assert_eq!(
        open,
        Some(InspectorAction::ShowArtifact("r1".into()).into())
    );

    state.plan_step = 1;
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-pill-r1" }]),
    );
}

#[test]
fn plan_attachment_thumbnails_and_pills_clear_the_plan_note_dock() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        status: OrchTaskStatus::NeedsDecision,
        changed_code: false,
        ..task()
    }];
    state.decisions = vec![OrchDecision {
        id: "d1".into(),
        task_id: "t1".into(),
        kind: "plan".into(),
        title: "Plan with design mockup".into(),
        status: "pending".into(),
        questions: vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "Looks good?".into(),
            section_heading: None,
            options: vec![OrchDecisionOption {
                id: "yes".into(),
                label: "Yes".into(),
                description: None,
                recommended: true,
                terminal_command: None,
                routing: None,
            }],
            allow_custom: true,
        }],
        ..Default::default()
    }];
    let spec = OrchArtifact {
        content: Some("# Overview\n\nShort plan summary.".into()),
        decision_id: Some("d1".into()),
        ..artifact("s1", "spec", "Plan spec")
    };
    let design = OrchArtifact {
        content: Some(
            "<template data-variant=\"A\"><div>Variant A</div></template>".into(),
        ),
        decision_id: Some("d1".into()),
        ..artifact("m1", "design", "Minimal Inline New Thread variants")
    };
    state.artifacts = vec![spec, design];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state.clone());
    shots(&mut app, "plan-design-attachment");
    let frame = app.render_frame().unwrap();
    let dock = frame
        .ui_tree
        .find_by_test_id("plan-note-dock")
        .expect("plan note dock");
    let thumb = frame
        .ui_tree
        .find_by_test_id("review-thumb-m1")
        .expect("design thumbnail");
    let pill = frame
        .ui_tree
        .find_by_test_id("artifact-pill-m1")
        .expect("design artifact pill");
    assert!(
        thumb.bounds.bottom() <= dock.bounds.y,
        "thumbnail {:?} overlaps the plan note dock {:?}",
        thumb.bounds,
        dock.bounds
    );
    assert!(
        pill.bounds.bottom() <= dock.bounds.y,
        "artifact pill {:?} overlaps the plan note dock {:?}",
        pill.bounds,
        dock.bounds
    );
    assert_eq!(
        app.click_test_id("review-thumb-m1").unwrap(),
        Some(InspectorAction::ShowArtifact("m1".into()).into())
    );
    let mut app = harness(state);
    assert_eq!(
        app.click_test_id("artifact-pill-m1").unwrap(),
        Some(InspectorAction::ShowArtifact("m1".into()).into())
    );
}

#[test]
fn the_model_on_a_review_card_opens_the_wrong_model_dialog_for_that_thread() {
    let mut reviewed = task();
    reviewed.model = "claude-sonnet-4-5".into();
    let mut state = showing(reviewed, changes());
    state.threads_dock_expanded = false;
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "dock-flag" },
            { "op": "click", "test_id": "card-model-flag" },
            { "op": "wait", "seconds": 0.4 },
            { "op": "assert_node", "test_id": "dock-flag-submit" }
        ]),
    );
    shots(&mut app, "review-model-flag");
    let flag = app.state().features.dock.flag.as_ref().unwrap();
    assert_eq!(flag.task_id, "t1");
}

#[test]
fn activity_summary_updates_do_not_turn_into_review_card_warnings() {
    let mut ready = task();
    ready.status = OrchTaskStatus::ReadyToShip;
    ready.current_activity = None;
    let mut state = showing(ready, changes());
    state.apply_orch_event(OrchEvent::TaskActivitySummaryUpdated {
        summary: OrchActivitySummary {
            task_id: "t1".into(),
            headline: "Unified Decision card header baselines, tracking, and wrapped-row alignment, with tests and lints passing.".into(),
            current_focus: None,
            ..Default::default()
        },
    });
    assert_eq!(
        state
            .features
            .inspector
            .summaries
            .get("t1")
            .map(|summary| summary.headline.as_str()),
        Some("Unified Decision card header baselines, tracking, and wrapped-row alignment, with tests and lints passing.")
    );
    assert_eq!(state.task_by_id("t1").unwrap().current_activity, None);
    assert!(!state.live_activity.contains_key("t1"));
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "review-warning" }]),
    );

    let mut interrupted = task();
    interrupted.status = OrchTaskStatus::ReadyToShip;
    interrupted.current_activity = Some(
        "Final checks were interrupted by a restart. Click Merge to ship anyway.".into(),
    );
    let mut state = showing(interrupted, changes());
    state.apply_orch_event(OrchEvent::TaskActivitySummaryUpdated {
        summary: OrchActivitySummary {
            task_id: "t1".into(),
            headline: "Updated till rounding.".into(),
            current_focus: Some("Updated till rounding.".into()),
            ..Default::default()
        },
    });
    assert_eq!(
        state.task_by_id("t1").unwrap().current_activity.as_deref(),
        Some("Final checks were interrupted by a restart. Click Merge to ship anyway.")
    );
    let mut app = harness(state);
    run(
        &mut app,
        json!([{
            "op": "assert_node",
            "test_id": "review-warning",
            "label_contains": "Final checks were interrupted by a restart"
        }]),
    );
}

#[test]
fn markdown_callouts_in_a_review_summary_are_regions_not_error_alerts() {
    let mut reviewed = task();
    reviewed.latest_summary = "\
> [!NOTE]
> Context note.

> [!TIP]
> Why / Mental model: Card headers align on one baseline.

> [!IMPORTANT]
> Keep the contract stable.

> [!WARNING]
> Check edge cases.

> [!CAUTION]
> Destructive operation."
        .into();
    let state = showing_in(with_test_results(), reviewed, changes());
    let mut app = harness(state);
    let tree = app.render_frame().unwrap().ui_tree;

    let alerts: Vec<&str> = tree
        .nodes
        .iter()
        .filter(|node| node.role == Role::Alert)
        .map(|node| node.label.as_str())
        .collect();
    assert!(
        alerts.is_empty(),
        "expected no Role::Alert nodes, got {alerts:?}"
    );

    for prefix in ["Note: ", "Tip: ", "Important: ", "Warning: ", "Caution: "] {
        assert!(
            tree.nodes
                .iter()
                .any(|node| node.role == Role::Region && node.label.starts_with(prefix)),
            "expected a Role::Region node starting with {prefix:?}"
        );
    }
}

#[test]
fn a_finished_or_failed_result_card_renders_its_markdown() {
    let summary = "\
### Capabilities Added
- **Bold** outcome with `inline code`

**Shared renderer:** one view for both cards.

```ts
const total: number = 1;
```

> [!TIP]
> **Why / Mental model:** one renderer.

> [!NOTE]
> Context note.";
    for status in [OrchTaskStatus::Completed, OrchTaskStatus::Failed] {
        let mut finished = task();
        finished.status = status;
        finished.latest_summary = summary.into();
        if status == OrchTaskStatus::Failed {
            finished.error = Some(
                "The worker's branch could not be brought back: Worker export-bundle failed".into(),
            );
        }
        let mut app = harness(showing_in(with_test_results(), finished, changes()));
        let tree = app.render_frame().unwrap().ui_tree;

        let labels: Vec<&str> = tree.nodes.iter().map(|node| node.label.as_str()).collect();
        for marker in ["###", "**", "`", "[!TIP]", "[!NOTE]"] {
            assert!(
                !labels.iter().any(|label| label.contains(marker)),
                "{marker} is shown literally in {labels:?}"
            );
        }
        for shown in ["Capabilities Added", "Bold", "const total"] {
            assert!(
                labels.iter().any(|label| label.contains(shown)),
                "{shown} is missing from {labels:?}"
            );
        }
        for prefix in ["Tip: ", "Note: "] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|node| node.role == Role::Region && node.label.starts_with(prefix)),
                "expected a {prefix:?} callout in {labels:?}"
            );
        }
        if status == OrchTaskStatus::Failed {
            for test_id in ["failed-retry", "failed-dismiss", "failed-open-activity"] {
                assert!(tree.find_by_test_id(test_id).is_some(), "{test_id}");
            }
        }
        let bounds = tree
            .nodes
            .iter()
            .find(|node| node.role == Role::Button && node.label.starts_with("Copy"))
            .unwrap_or_else(|| panic!("no Copy button in {labels:?}"))
            .bounds;
        app.take_effects();
        run(
            &mut app,
            json!([{ "op": "click_point", "x": bounds.x + bounds.width / 2.0, "y": bounds.y + bounds.height / 2.0 }]),
        );
        let effects = app.take_effects();
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                BackendEffect::Native(NativeAction::CopyText(code)) if code.contains("const total")
            )),
            "Copy did not copy the block: {effects:?}"
        );
        shots(&mut app, &format!("result-markdown-{status:?}"));
    }
}

#[test]
fn a_thread_with_unmerged_branch_and_no_worktree_path_shows_merge_to_main() {
    let mut branch_only = task();
    branch_only.title = "Plan: MCP harness for aoe Studio".into();
    branch_only.branch = Some("roger/plan-mcp-harness-for-aoe-studio-otaskce0".into());
    branch_only.base_branch = Some("main".into());
    branch_only.worktree_path = None;
    branch_only.changed_code = true;

    let diff_with_commit = json!({
        "available": true,
        "commits_ahead": 1,
        "files": [
            { "path": "src/mcp/harness.rs", "status": "A", "additions": 42, "deletions": 0 }
        ]
    });

    let state = showing(branch_only, diff_with_commit);
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merge to main" },
            { "op": "assert_node", "test_id": "deck-dismiss", "label_contains": "Close" },
            { "op": "assert_absent", "test_id": "review-approve" }
        ]),
    );
    let tree = run_tree(&mut app);
    assert!(!tree.contains("merging by hand"), "{tree}");
    assert_eq!(pressed_on(&state, "task-merge-t1"), post("merge", None));
    assert_eq!(
        state.review_primary_action("t1"),
        Some(UiAction::MergeTask("t1".into()))
    );

    let mut remote_branch = task();
    remote_branch.worktree_path = None;
    remote_branch.node_id = Some("node-studio".into());
    remote_branch.changed_code = false;
    let commit_only_diff = json!({
        "available": true,
        "commits_ahead": 1,
        "files": []
    });
    let mut remote_app = harness(showing(remote_branch, commit_only_diff));
    run(
        &mut remote_app,
        json!([
            { "op": "assert_node", "test_id": "task-merge-t1", "label_contains": "Merge to main" },
            { "op": "assert_absent", "test_id": "review-approve" }
        ]),
    );

    let mut clean_branch = task();
    clean_branch.worktree_path = None;
    let mut clean_app = harness(showing(clean_branch, no_changes()));
    run(
        &mut clean_app,
        json!([
            { "op": "assert_node", "test_id": "review-accept", "label_contains": "Accept" },
            { "op": "assert_absent", "test_id": "task-merge-t1" },
            { "op": "assert_absent", "test_id": "review-approve" }
        ]),
    );
}

fn outcome_tree(state: AppState, task: OrchTask, name: &str) -> String {
    let mut app = harness(showing_in(state, task, changes()));
    shots(&mut app, name);
    run(&mut app, json!([{ "op": "assert_node", "test_id": "task-merge-t1" }]));
    app.dump_tree().expect("tree")
}

fn with_test_results() -> AppState {
    let mut state = live();
    state.artifacts.push(OrchArtifact {
        id: "art1".into(),
        task_id: "t1".into(),
        kind: "test_results".into(),
        title: "Till tests".into(),
        content: Some(json!({ "cases": [{ "name": "rounds", "status": "failed" }] }).to_string()),
        ..Default::default()
    });
    state
}

fn looped(mode: LoopMode, exit_code: Option<i32>) -> OrchTask {
    OrchTask {
        loop_config: Some(OrchLoopConfig {
            mode,
            ..Default::default()
        }),
        loop_state: Some(OrchLoopState {
            phase: LoopPhase::Stopped,
            stop_reason: Some(LoopStopReason::Passed),
            last_check: Some(OrchLoopCheckResult {
                passed: true,
                exit_code,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..task()
    }
}

#[test]
fn the_review_outcome_waits_for_test_results_or_a_shell_check() {
    const OUTCOME: &str = "Refunds use the same path";
    const PENDING: &str = "appears once tests have run";

    for (name, waiting) in [
        ("outcome-pending", task()),
        ("outcome-self-check", looped(LoopMode::SelfCheck, Some(0))),
        ("outcome-unfinished-check", looped(LoopMode::ShellCheck, None)),
    ] {
        let tree = outcome_tree(live(), waiting, name);
        assert!(tree.contains(PENDING) && !tree.contains(OUTCOME), "{name}:\n{tree}");
        let dock_only = usize::from(name != "outcome-pending");
        assert_eq!(tree.matches("badge \"Loop 1/5 · Passed\"").count(), dock_only, "{name}:\n{tree}");
        assert!(!tree.contains("id=review-checks-strip"), "{name}:\n{tree}");
    }

    for (name, state, tested) in [
        ("outcome-results", with_test_results(), task()),
        ("outcome-shell-check", live(), looped(LoopMode::ShellCheck, Some(0))),
    ] {
        let tree = outcome_tree(state, tested, name);
        assert!(tree.contains(OUTCOME) && !tree.contains(PENDING), "{name}:\n{tree}");
    }
}

#[test]
fn the_review_outcome_appears_when_results_arrive_on_an_open_card() {
    let mut app = harness(showing(task(), changes()));
    run(&mut app, json!([{ "op": "assert_node", "test_id": "review-outcome-pending" }]));
    app.state_mut().artifacts = with_test_results().artifacts;
    run(&mut app, json!([{ "op": "assert_absent", "test_id": "review-outcome-pending" }]));
}
