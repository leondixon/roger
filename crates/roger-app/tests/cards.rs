#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ArtifactsAction, CanvasMode, CardsAction, DocumentAction, FontKind, FontWeight, PaintCommand,
    ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::features::cards::approval_field;
use roger_state::{ApiError, AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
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

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.chat = Some(Chat {
        id: "chat_main".into(),
        project_id: Some("p1".into()),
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

fn slack_post(state: &mut AppState) {
    state.apply_server_event(ServerEvent::ApprovalRequested(ApprovalRequestRecord {
        id: "a1".into(),
        chat_id: Some("chat_main".into()),
        source: "slack".into(),
        action: "slack.post".into(),
        summary: "Post the release note".into(),
        payload: json!({
            "channel": "C1",
            "thread_ts": "171.2",
            "text": "Release *1.4* is out, thanks @Ada\n> Fixes the till rounding\nNotes: <https://example.com/notes|read them>",
            "recipient": { "id": "C1", "label": "shop-floor", "kind": "channel" },
            "posting_as": { "name": "mo", "kind": "user" },
            "mentions": [{ "id": "U1", "name": "Ada" }]
        }),
        status: "pending".into(),
        ..Default::default()
    }));
}

#[test]
fn a_slack_post_is_edited_reverted_and_rejected_with_a_reason() {
    let mut state = live();
    slack_post(&mut state);
    let mut app = harness(state);
    shots(&mut app, "approval-slack");
    let text = approval_field("a1", "text");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve once" },
            { "op": "assert_node", "test_id": "appr-notifies", "label_contains": "Ada" },
            { "op": "assert_node", "test_id": "appr-destination", "label_contains": "#shop-floor" },
            { "op": "click", "test_id": "appr-view-raw" },
            { "op": "click", "test_id": text },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "Release 1.4 is out" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve edited · once" },
            { "op": "assert_node", "test_id": "appr-hint", "label_contains": "1 field edited" },
            { "op": "assert_absent", "test_id": "appr-notifies" }
        ]),
    );
    shots(&mut app, "approval-slack-edited");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "appr-revert-message-text" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve once" },
            { "op": "click", "test_id": "appr-payload" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_node", "test_id": "appr-confirm-reject" },
            { "op": "assert_absent", "test_id": "appr-approve" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_node", "test_id": "appr-approve" },
            { "op": "click", "test_id": "appr-reject" },
            { "op": "type_text", "text": "Wrong week" }
        ]),
    );
    shots(&mut app, "approval-slack-reject");
    assert!(!app.state().is_answering_approval("a1"));
    run(&mut app, json!([{ "op": "press_key", "key": "Enter" }]));
    assert!(app.state().is_answering_approval("a1"));
}

#[test]
fn a_slack_post_edits_in_formatted_view_and_preserves_original_when_untouched() {
    let original = "Release *1.4* is out, thanks @Ada\n> Fixes the till rounding\nNotes: <https://example.com/notes|read them>";
    let mut state = live();
    slack_post(&mut state);
    let mut app = harness(state);
    let text_id = approval_field("a1", "text");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": text_id },
            { "op": "assert_focus", "test_id": text_id },
            { "op": "click", "test_id": "titlebar" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve once" }
        ]),
    );
    let approval = app.state().pending_approvals[0].clone();
    assert!(app.state().approval_form(&approval).edited.is_empty());
    assert_eq!(app.state().approval_form(&approval).text, original);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": text_id },
            { "op": "press_key", "key": "cmd+down" },
            { "op": "press_key", "key": "Enter" },
            { "op": "press_key", "key": "cmd+b" },
            { "op": "type_text", "text": "Update" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve edited · once" }
        ]),
    );
    assert!(!app.state().is_answering_approval("a1"));
    let approval = app.state().pending_approvals[0].clone();
    assert_eq!(
        app.state().approval_form(&approval).text,
        format!("{original}\n*Update*")
    );

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "appr-view-raw" },
            { "op": "assert_node", "test_id": text_id, "value_contains": "*Update*" },
            { "op": "click", "test_id": "appr-view-formatted" },
            { "op": "click", "test_id": text_id },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve edited · once" }
        ]),
    );
}

#[test]
fn a_slack_post_moves_to_another_conversation() {
    let mut state = live();
    slack_post(&mut state);
    state.features.slack.channels = vec![
        SlackChannel {
            id: "C1".into(),
            name: "shop-floor".into(),
            kind: SlackConversationKind::Channel,
            ..Default::default()
        },
        SlackChannel {
            id: "D7".into(),
            name: "Ada".into(),
            kind: SlackConversationKind::Dm,
            ..Default::default()
        },
    ];
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "appr-destination" }]),
    );
    shots(&mut app, "approval-destinations");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "appr-channel-D7" },
            { "op": "assert_absent", "test_id": "appr-channel-D7" },
            { "op": "assert_node", "test_id": "appr-destination", "label_contains": "Ada (direct message)" },
            { "op": "assert_node", "test_id": "appr-reply", "label_contains": "Sends as a new message" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve edited · once" }
        ]),
    );
}

#[test]
fn a_linear_update_takes_a_new_status() {
    let mut state = live();
    state.apply_server_event(ServerEvent::ApprovalRequested(ApprovalRequestRecord {
        id: "a2".into(),
        source: "linear".into(),
        action: "linear.issue.update".into(),
        summary: "Move ENG-42 to review".into(),
        payload: json!({ "id": "ENG-42", "status": "Todo", "priority": "High", "title": "Till rounding" }),
        status: "pending".into(),
        ..Default::default()
    }));
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "appr-status" }]),
    );
    shots(&mut app, "approval-linear-menu");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "appr-status-4" },
            { "op": "assert_node", "test_id": "appr-status", "label_contains": "Status: In Review" },
            { "op": "assert_node", "test_id": "appr-approve", "label_contains": "Approve edited · once" }
        ]),
    );
    shots(&mut app, "approval-linear");
}

fn permission(state: &mut AppState, chat_id: &str) {
    let option = |id: &str, name: &str, kind: &str| PermissionOption {
        option_id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    state.apply_server_event(ServerEvent::PermissionRequested(PermissionRequestEvent {
        id: "p1".into(),
        chat_id: chat_id.into(),
        agent_id: "claude".into(),
        kind: "execute".into(),
        title: "Run the till tests".into(),
        tool_call_id: "tc1".into(),
        options: vec![
            option("once", "Yes", "allow_once"),
            option("folder", "Yes, for this folder", "allow_once"),
            option("no", "No", "reject_once"),
        ],
        ..Default::default()
    }));
    let call = ToolCallRecord {
        id: "tc1".into(),
        input: Some(json!({
            "command": "cargo test -p till\ncargo clippy\necho one\necho two\necho three\necho four\necho five"
        })),
        ..Default::default()
    };
    state.apply_server_event(ServerEvent::ChatToolCall {
        chat_id: chat_id.into(),
        tool_call: call,
    });
}

#[test]
fn a_permission_shows_its_command_and_escape_denies_only_from_the_card() {
    let mut state = live();
    permission(&mut state, "chat_main");
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "perm-allow-once", "label_contains": "Allow once" },
            { "op": "assert_node", "test_id": "perm-allow-session" },
            { "op": "assert_node", "test_id": "perm-always" },
            { "op": "assert_node", "test_id": "perm-option-folder", "label_contains": "Yes, for this folder" },
            { "op": "assert_node", "test_id": "perm-preview-toggle", "label_contains": "Show all 7 lines" },
            { "op": "press_key", "key": "Escape" }
        ]),
    );
    assert!(!app.state().is_answering_permission("p1"));
    shots(&mut app, "permission");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "perm-preview-toggle" },
            { "op": "assert_node", "test_id": "perm-preview-toggle", "label_contains": "Show less" },
            { "op": "press_key", "key": "Escape" }
        ]),
    );
    assert!(app.state().is_answering_permission("p1"));
}

#[test]
fn a_thread_permission_offers_nothing_that_would_not_last() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_7".into(),
        ticket_number: 7,
        title: "Fix till rounding".into(),
        status: OrchTaskStatus::NeedsApproval,
        project_id: Some("p1".into()),
        branch: Some("roger/till".into()),
        ..Default::default()
    }];
    permission(&mut state, "otask_7");
    let mut app = harness(state);
    shots(&mut app, "permission-thread");
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "perm-allow-session" },
            { "op": "assert_absent", "test_id": "perm-always" },
            { "op": "click", "test_id": "perm-allow-once" }
        ]),
    );
    assert!(app.state().is_answering_permission("p1"));
}

fn three_question_plan(state: &mut AppState) {
    let option = |id: &str, label: &str, recommended| OrchDecisionOption {
        id: id.into(),
        label: label.into(),
        recommended,
        ..Default::default()
    };
    let question = |id: &str, prompt: &str| OrchDecisionQuestion {
        id: id.into(),
        prompt: prompt.into(),
        options: vec![
            option(&format!("{id}_a"), "Keep it", true),
            option(&format!("{id}_b"), "Change it", false),
        ],
        allow_custom: true,
        ..Default::default()
    };
    state.tasks = vec![OrchTask {
        id: "otask_3".into(),
        ticket_number: 3,
        title: "Round till totals".into(),
        status: OrchTaskStatus::NeedsDecision,
        project_id: Some("p1".into()),
        work_stage: "plan".into(),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "odec_3".into(),
        task_id: "otask_3".into(),
        kind: "plan".into(),
        title: "Round till totals".into(),
        summary: "Round at the end of the sale rather than per line.".into(),
        questions: vec![
            question("q1", "Where should rounding live?"),
            question("q2", "Which coins count?"),
            question("q3", "Should refunds round too?"),
        ],
        status: "pending".into(),
        ..Default::default()
    }];
}

fn dismiss_plan(app: &mut TestHarness<impl ViewRenderer>) -> ApiCommand {
    run(app, json!([{ "op": "click", "test_id": "deck-dismiss" }]));
    app.take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) if matches!(*command, ApiCommand::Decision(_)) => {
                Some(*command)
            }
            _ => None,
        })
        .unwrap()
}

fn notices(app: &TestHarness<impl ViewRenderer>) -> Vec<&str> {
    let toasts = &app.state().features.shell.toasts;
    toasts.iter().map(|toast| toast.message.as_str()).collect()
}

#[test]
fn dismissing_a_plan_says_that_the_thread_is_closed() {
    let mut state = live();
    three_question_plan(&mut state);
    let mut dismissed = state.decisions[0].clone();
    dismissed.status = "dismissed".into();
    let mut app = harness(state);
    let command = dismiss_plan(&mut app);
    assert!(notices(&app).is_empty());

    let reply = DecisionReply::Dismiss(Box::new(dismissed));
    app.state_mut()
        .apply_response(&command, ApiResponse::Decision(reply));
    assert_eq!(notices(&app), ["Plan dismissed — thread closed"]);
}

#[test]
fn a_refused_dismissal_is_not_announced_as_done() {
    let mut state = live();
    three_question_plan(&mut state);
    let mut app = harness(state);
    let command = dismiss_plan(&mut app);

    app.state_mut()
        .apply_failure(&command, &ApiError::local("database is locked"));
    assert_eq!(notices(&app), ["Couldn't dismiss the card: database is locked"]);
}

#[test]
fn a_plan_sends_every_answer_with_its_note() {
    let mut state = live();
    three_question_plan(&mut state);
    let mut app = harness(state);
    shots(&mut app, "plan-document");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "option-odec_3-q1_b" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "option-odec_3-other" },
            { "op": "click", "test_id": "step-note:odec_3:q2" },
            { "op": "type_text", "text": "Only five pence" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "step-note:odec_3:q3" },
            { "op": "type_text", "text": "Mind the receipts" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "note:odec_3" },
            { "op": "type_text", "text": "Ship it carefully" }
        ]),
    );
    shots(&mut app, "plan-approve");
    let answers = app.state().answers("odec_3");
    assert_eq!(answers["q1"].option_id, "q1_b");
    assert_eq!(answers["q2"].custom_text, "Only five pence");
    assert_eq!(answers["q3"].option_id, "q3_a");
    assert_eq!(answers["q3"].note, "Mind the receipts");
    assert_eq!(app.state().decision_note("odec_3"), "Ship it carefully");
    run(&mut app, json!([{ "op": "click", "test_id": "decision-approve" }]));
    let decision = &app.state().decisions[0];
    assert_eq!(decision.outcome.as_deref(), Some("approved"));
    let answer = decision.answer.clone().unwrap_or_default();
    for part in [
        "Change it",
        "Only five pence",
        "Keep it",
        "Mind the receipts",
        "Ship it carefully",
    ] {
        assert!(answer.contains(part), "{part} missing from {answer}");
    }
}

#[test]
fn plan_approve_summary_renders_markdown_instead_of_raw_syntax() {
    let mut state = live();
    three_question_plan(&mut state);
    state.decisions[0].summary = concat!(
        "**Routing:** `medium` with `stopReason: \"refusal\"` is **not confirmed**.\n\n",
        "See [the guide](https://example.com/guide) for details."
    )
    .into();
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-approve-summary" }
        ]),
    );
    shots(&mut app, "plan-approve-markdown");

    let frame = app.render_frame().unwrap();
    let spans: Vec<_> = frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| &text.spans)
        .collect();

    assert!(
        spans.iter().any(|span| {
            span.text.contains("Routing:")
                && matches!(span.weight, FontWeight::Bold | FontWeight::SemiBold)
        }),
        "expected bold 'Routing:' span, got {spans:?}"
    );
    assert!(
        spans.iter().any(|span| {
            span.text.contains("not confirmed")
                && matches!(span.weight, FontWeight::Bold | FontWeight::SemiBold)
        }),
        "expected bold 'not confirmed' span, got {spans:?}"
    );
    assert!(
        spans
            .iter()
            .any(|span| span.text.contains("medium") && span.font == FontKind::Mono),
        "expected inline code 'medium' span, got {spans:?}"
    );
    assert!(
        spans.iter().any(|span| {
            span.text.contains("stopReason: \"refusal\"") && span.font == FontKind::Mono
        }),
        "expected inline code 'stopReason: \"refusal\"' span, got {spans:?}"
    );
    assert!(
        spans
            .iter()
            .any(|span| span.text.contains("the guide") && span.underline),
        "expected underlined link 'the guide' span, got {spans:?}"
    );

    let tree = app
        .run_script_json(r#"[{ "op": "dump_tree" }]"#)
        .unwrap()
        .final_tree;
    assert!(
        tree.contains("Ready to approve · 3 decisions settled"),
        "{tree}"
    );
    assert!(!tree.contains("**Routing:**"), "raw bold markers leaked: {tree}");
    assert!(!tree.contains("`medium`"), "raw code backticks leaked: {tree}");
    assert!(
        !tree.contains("**not confirmed**"),
        "raw bold markers leaked: {tree}"
    );
}

fn plan_reply(state: &mut AppState) {
    three_question_plan(state);
    state.features.cards.plan_replies = vec![OrchPlanReply {
        id: "reply_1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        kind: "reply".into(),
        title: "Round refunds too".into(),
        status: "open".into(),
        quotes: vec![OrchPlanQuote {
            text: "Round at the end of the sale".into(),
            section_heading: Some("Totals".into()),
            ..Default::default()
        }],
        messages: vec![
            OrchDecisionChatMessage {
                id: "m1".into(),
                role: "user".into(),
                content: "Do refunds follow the same rule?".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "m2".into(),
                role: "assistant".into(),
                content: "Not yet. I can add them to the **same** step.".into(),
                ..Default::default()
            },
        ],
        proposed_change: Some(OrchPlanChange {
            summary: "Round refunds with sales".into(),
            edits: vec![OrchPlanEdit {
                section_heading: Some("Totals".into()),
                before: "Round sale totals.".into(),
                after: "Round sale and refund totals.".into(),
            }],
        }),
        ..Default::default()
    }];
}

#[test]
fn floating_pills_inline_diffs_and_side_chat_work_end_to_end() {
    let mut state = live();
    three_question_plan(&mut state);
    let base_spec = "## Phased Rollout\n\n\
Every existing workspace will enter a 30-day mandatory migration window.\n\n\
During cutover we freeze workspace writes for 15 minutes and export all rows manually.\n\n\
- Legacy CSV import for admins.\n\n\
| Tier | Seats |\n| --- | --- |\n| Pro | 25 seats |";
    let updated_spec = "## Phased Rollout\n\n\
Every existing workspace can join a 7-day opt-in preview.\n\n\
Cutover runs with zero downtime via dual-write shadow tables once parity checks pass.\n\n\
- Audit trail for compliance.\n\n\
| Tier | Seats |\n| --- | --- |\n| Pro | 50 seats |\n| Enterprise | Unlimited |";
    state.artifacts = vec![OrchArtifact {
        id: "spec_live".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Rollout spec".into(),
        content: Some(updated_spec.into()),
        version: 2,
        ..Default::default()
    }];
    state.features.chats.plan_side_chats = vec![
        OrchPlanSideChat {
            id: "pill_1".into(),
            decision_id: "odec_3".into(),
            task_id: "otask_3".into(),
            title: "Tighten rollout copy".into(),
            section_heading: Some("Phased Rollout".into()),
            status: "open".into(),
            applied_live: true,
            base_spec_snapshot: Some(base_spec.into()),
            edits: vec![OrchPlanSideChatEdit {
                id: "ed_1".into(),
                summary: "Shorten preview window & rewrite cutover".into(),
                spec_edits: vec![OrchPlanEdit {
                    section_heading: Some("Phased Rollout".into()),
                    before: "30-day mandatory migration window".into(),
                    after: "7-day opt-in preview".into(),
                }],
                ..Default::default()
            }],
            messages: vec![OrchDecisionChatMessage {
                id: "m1".into(),
                role: "assistant".into(),
                content: "Updated the rollout copy inline.".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        OrchPlanSideChat {
            id: "pill_2".into(),
            decision_id: "odec_3".into(),
            task_id: "otask_3".into(),
            title: "Check trial question".into(),
            question_id: Some("q1".into()),
            status: "open".into(),
            working: true,
            ..Default::default()
        },
    ];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-refinement-pills" },
            { "op": "assert_node", "test_id": "plan-pill-pill_1" },
            { "op": "assert_node", "test_id": "plan-pill-pill_2" },
            { "op": "assert_node", "test_id": "plan-inline-view-diff" },
            { "op": "assert_node", "test_id": "plan-inline-view-clean" },
            { "op": "assert_node", "test_id": "plan-inline-view-base" },
            { "op": "click", "test_id": "plan-inline-view-base" },
            { "op": "click", "test_id": "plan-inline-view-diff" },
            { "op": "click", "test_id": "plan-pill-pill_1" },
            { "op": "assert_node", "test_id": "plan-split-side" },
            { "op": "assert_node", "test_id": "plan-side-undo-ed_1" },
            { "op": "assert_node", "test_id": "plan-side-revert" },
            { "op": "assert_node", "test_id": "plan-side-done" }
        ]),
    );
    shots(&mut app, "plan-floating-pills-live");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-side-done" }
        ]),
    );
    assert!(app.state().is_loading(PlanCommand::SettleSideChat {
        decision_id: "odec_3".into(),
        chat_id: "pill_1".into(),
        settled: true,
    }));
}

#[test]
fn long_floating_refinement_pill_truncates_inside_pill_before_close_button() {
    let mut state = live();
    three_question_plan(&mut state);
    let long_title = "For now, it'll only need to support Arch because other distros come later";
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "pill_long".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: long_title.into(),
        status: "open".into(),
        working: true,
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    let frame = app.render_frame().expect("a frame");
    let main_btn = frame
        .ui_tree
        .find_by_test_id("plan-pill-pill_long")
        .expect("pill main button");
    let close_btn = frame
        .ui_tree
        .find_by_test_id("plan-pill-settle-pill_long")
        .expect("pill close button");
    assert!(
        main_btn.bounds.right() <= close_btn.bounds.x,
        "main button {:?} overlaps close button {:?}",
        main_btn.bounds,
        close_btn.bounds
    );
    let painted_title = frame
        .paint_list
        .commands
        .iter()
        .find_map(|command| match command {
            roger_core::PaintCommand::Text {
                text,
                bounds,
                style,
            } if text.starts_with("For now,") => Some((text, bounds, style)),
            _ => None,
        })
        .expect("painted pill title");
    assert!(
        painted_title.0.ends_with('…'),
        "expected truncated pill title, got {:?}",
        painted_title.0
    );
    let measured = roger_text::FontEngine::new()
        .measure(painted_title.0, painted_title.2, None)
        .width;
    assert!(
        painted_title.1.x + measured <= close_btn.bounds.x,
        "painted title {:?} (right={}) overlaps close button (x={})",
        painted_title.0,
        painted_title.1.x + measured,
        close_btn.bounds.x
    );
    shots(&mut app, "plan-floating-pill-long-title");
}

#[test]
fn a_plan_side_chat_is_read_answered_and_merged() {
    let mut state = live();
    three_question_plan(&mut state);
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Refunds".into(),
        highlight_text: "Round at the end of the sale".into(),
        status: "open".into(),
        messages: vec![OrchDecisionChatMessage {
            id: "s1".into(),
            role: "assistant".into(),
            content: "Refunds would follow the sale.".into(),
            ..Default::default()
        }],
        edits: vec![OrchPlanSideChatEdit {
            id: "e1".into(),
            summary: "Round refunds".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Totals".into()),
                before: "Sales only.".into(),
                after: "Sales and refunds.".into(),
            }],
            ..Default::default()
        }],
        draft_spec_markdown: Some("## Totals\n\nSales and refunds.".into()),
        ..Default::default()
    }];
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some("## Totals\n\nSales only.".into()),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "plan-side-tab-side_1" }]),
    );
    for (width, side_by_side) in [(1680.0, true), (1100.0, false)] {
        app.set_viewport(Size::new(width, 1000.0));
        shots(&mut app, &format!("plan-split-{side_by_side}"));
        let card = bounds(&mut app, "active-deck-card");
        let plan = bounds(&mut app, "plan-split-main");
        let side = bounds(&mut app, "plan-split-side");
        if side_by_side {
            assert!(plan.x + plan.width <= side.x, "{plan:?} {side:?}");
            assert_eq!(plan.y, side.y);
        } else {
            assert!(plan.y + plan.height <= side.y, "{plan:?} {side:?}");
        }
        assert!(side.height > 200.0, "{side:?}");
        for part in [plan, side] {
            assert!(part.y + part.height <= card.y + card.height, "{part:?} {card:?}");
        }
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "decision-next-step" },
                { "op": "assert_node", "test_id": "chat:plan:side_1" }
            ]),
        );
    }
    app.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-side:side_1", "label_contains": "Messages" },
            { "op": "assert_node", "test_id": "plan-side-undo-e1" }
        ]),
    );
    shots(&mut app, "plan-side-chat");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "plan-side-view-draft" },
            { "op": "assert_node", "test_id": "plan-side-draft", "label_contains": "Branch preview" },
            { "op": "click", "test_id": "plan-side-view-base" },
            { "op": "assert_node", "test_id": "plan-side-draft", "label_contains": "Base plan" }
        ]),
    );
    shots(&mut app, "plan-side-base");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "plan-side-view-chat" },
            { "op": "click", "test_id": "plan-side-model-button" },
            { "op": "click", "test_id": "plan-side-model-" }
        ]),
    );
    assert!(app.state().is_loading(PlanCommand::SetSideChatModel {
        decision_id: "odec_3".into(),
        chat_id: "side_1".into(),
        body: PatchSideChatModelBody {
            model_override: None
        },
    }));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-side-merge" },
            { "op": "click", "test_id": "chat:plan:side_1" },
            { "op": "type_text", "text": "And exchanges?" },
            { "op": "click", "test_id": "chat:plan:side_1-send" }
        ]),
    );
    assert!(app.state().is_loading(PlanCommand::SendSideChatMessage {
        decision_id: "odec_3".into(),
        chat_id: "side_1".into(),
        body: SendPlanSideChatMessageBody {
            content: "And exchanges?".into(),
            attachments: vec![],
            model_override: None,
        },
    }));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-reply-home" },
            { "op": "assert_node", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "plan-step-4" },
            { "op": "click", "test_id": "decision-approve" },
            { "op": "assert_node", "test_id": "plan-unmerged-merge" }
        ]),
    );
    shots(&mut app, "plan-unmerged");
    assert_eq!(app.state().decisions[0].status, "pending");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "plan-unmerged-approve" }]),
    );
    assert_eq!(app.state().decisions[0].status, "resolved");
}

#[test]
fn a_put_away_card_is_opened_from_the_strip() {
    let mut state = live();
    three_question_plan(&mut state);
    let mut second = state.tasks[0].clone();
    second.id = "otask_4".into();
    second.ticket_number = 4;
    second.title = "Print the daily summary".into();
    let mut decision = state.decisions[0].clone();
    decision.id = "odec_4".into();
    decision.task_id = "otask_4".into();
    state.tasks.push(second);
    state.decisions.push(decision);
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Orbit25));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "orbit-card-strip", "label_contains": "Cards waiting for you" },
            { "op": "assert_node", "test_id": "orbit-card-0", "label_contains": "Open ORC-3: Round till totals — Plan" }
        ]),
    );
    shots(&mut app, "card-strip");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "orbit-card-1" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, CanvasMode::Cards);
    assert_eq!(app.state().selected_deck_index, 1);
}

#[test]
fn a_decision_note_is_typed_into_an_editor_and_sent_with_enter() {
    let mut state = live();
    three_question_plan(&mut state);
    state.decisions[0].kind = "decision".into();
    state.decisions[0].questions.truncate(1);
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "note:odec_3-attach", "label_contains": "Attach files or images" },
            { "op": "click", "test_id": "note:odec_3" },
            { "op": "type_text", "text": "Keep pennies" },
            { "op": "press_key", "key": "Enter" }
        ]),
    );
    let decision = &app.state().decisions[0];
    assert_eq!(decision.status, "resolved");
    assert!(decision.answer.as_deref().is_some_and(|answer| answer.contains("Keep pennies")));
}

#[test]
fn a_revised_plan_is_compared_with_the_version_last_reviewed() {
    let mut state = live();
    three_question_plan(&mut state);
    let spec = |id: &str, decision: &str, at: &str, content: &str| OrchArtifact {
        id: id.into(),
        task_id: "otask_3".into(),
        decision_id: Some(decision.into()),
        kind: "spec".into(),
        content: Some(content.into()),
        created_at: at.into(),
        ..Default::default()
    };
    state.artifacts = vec![
        spec(
            "a2",
            "odec_3",
            "2026-02-01T00:00:00Z",
            "## Totals\n\nRound **once**, at the end of the sale.\n\n## Coins\n\nPennies count.\n\n## Refunds\n\nRefunds round the same way.",
        ),
        spec(
            "a1",
            "odec_2",
            "2026-01-01T00:00:00Z",
            "## Totals\n\nRound each line.\n\n## Coins\n\nPennies count.",
        ),
    ];
    state.decisions[0].questions[0].section_heading = Some("Refunds".into());
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-section-0", "label_contains": "Totals" },
            { "op": "assert_node", "test_id": "plan-section-1", "label_contains": "Refunds · 2D" },
            { "op": "assert_absent", "test_id": "plan-decision-0" },
            { "op": "click", "test_id": "plan-section-1" },
            { "op": "assert_node", "test_id": "plan-decision-0", "label_contains": "Decision 1" },
            { "op": "click", "test_id": "plan-section-1" },
            { "op": "assert_absent", "test_id": "plan-decision-0" },
            { "op": "click", "test_id": "plan-show-changes" },
            { "op": "assert_node", "test_id": "plan-section-1", "label_contains": "Coins" }
        ]),
    );
    shots(&mut app, "plan-sections");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "plan-compare" },
            { "op": "assert_node", "test_id": "plan-compare", "label_contains": "Hide comparison" }
        ]),
    );
    shots(&mut app, "plan-compare");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "plan-ai-summary" }
        ]),
    );
    shots(&mut app, "plan-summary");
    let command = app.state().plan_summary_command().unwrap();
    assert!(app.state().is_loading(command));
}

#[test]
fn a_plan_links_to_the_linear_issue_it_is_for() {
    let mut state = live();
    three_question_plan(&mut state);
    state.tasks[0].work_key = Some("TILL-12".into());
    state.linear_issues = vec![LinearAssignedIssue {
        id: "lin-12".into(),
        identifier: "TILL-12".into(),
        title: "Totals drift by a penny".into(),
        url: "https://linear.app/orchard/issue/TILL-12".into(),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-ticket-open", "label_contains": "Open TILL-12 in Linear" }
        ]),
    );
    let frame = app.render_frame().unwrap();
    assert!(!format!("{:?}", frame.paint_list.commands).contains("TILL-12 Totals drift"));
    shots(&mut app, "plan-ticket");
}

#[test]
fn a_crowded_permission_header_ends_its_text_with_an_ellipsis() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_7".into(),
        ticket_number: 7,
        title: "Fix how the till rounds split bills across several payment cards".into(),
        status: OrchTaskStatus::NeedsApproval,
        project_id: Some("p1".into()),
        branch: Some("roger/till-rounding-for-split-bills".into()),
        model: "claude-opus-4-5-with-a-long-preview-name".into(),
        ..Default::default()
    }];
    permission(&mut state, "otask_7");
    let mut app = harness(state);
    shots(&mut app, "permission-crowded");
    let frame = app.render_frame().expect("a frame");
    let cut = frame.paint_list.commands.iter().filter(|command| {
        matches!(command, roger_core::PaintCommand::Text { text, .. } if text.ends_with('…'))
    });
    assert!(cut.count() > 0, "nothing was cut with an ellipsis");
}

#[test]
fn a_plan_without_a_spec_shows_its_summary_as_formatted_text() {
    let mut state = live();
    three_question_plan(&mut state);
    state.decisions[0].summary = "Round **once**, in `round_total`.".into();
    let mut app = harness(state);
    let tree = app
        .run_script_json(r#"[{ "op": "dump_tree" }]"#)
        .unwrap()
        .final_tree;
    shots(&mut app, "plan-summary-markdown");
    assert!(tree.contains("once") && tree.contains("round_total"), "{tree}");
    assert!(!tree.contains("**") && !tree.contains('`'), "{tree}");
}

fn bounds(app: &mut TestHarness<impl ViewRenderer>, id: &str) -> roger_core::Rect {
    let frame = app.render_frame().unwrap();
    frame.ui_tree.find_by_test_id(id).unwrap().bounds
}

#[test]
fn a_tall_launcher_draft_scrolls_and_leaves_the_chat_card_footer_clear() {
    let mut state = live();
    state.standalone_chats = vec![serde_json::from_value(
        json!({ "id": "s1", "title": "Till notes", "status": "open" }),
    )
    .unwrap()];
    state.features.chats.standalone_open = true;
    let mut heights = Vec::new();
    for lines in [1, 12, 60] {
        state.composer_text = vec!["Count the tills again"; lines].join("\n");
        let mut app = harness(state.clone());
        shots(&mut app, &format!("launcher-draft-{lines}"));
        let card = bounds(&mut app, "active-deck-card");
        let launcher = bounds(&mut app, "launcher");
        assert!(
            card.y + card.height <= launcher.y,
            "{lines} lines: card {card:?} launcher {launcher:?}"
        );
        heights.push((launcher.height, launcher.y + launcher.height, launcher.x));
    }
    assert!(heights[1].0 > heights[0].0);
    assert_eq!(heights[1], heights[2], "{heights:?}");
}

#[test]
fn a_cut_off_plan_side_chat_reply_stays_on_screen() {
    let mut state = live();
    three_question_plan(&mut state);
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Refunds".into(),
        status: "open".into(),
        error: Some("lost".into()),
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-pill-side_1" },
            { "op": "assert_node", "test_id": "plan-side-retry" }
        ]),
    );
}

#[test]
fn a_passage_quoted_in_an_open_reply_is_highlighted_in_the_plan() {
    let mut state = live();
    plan_reply(&mut state);
    state.features.cards.plan_replies[0].quotes[0].text = "once, at the\nend of the sale".into();
    state.artifacts = vec![OrchArtifact {
        id: "a2".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some("## Totals\n\nRound **once**, at the end of the sale. Pennies count.".into()),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    let marked: String = app
        .render_frame()
        .unwrap()
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| &text.spans)
        .filter(|span| span.underline && span.chip.is_some())
        .map(|span| span.text.as_str())
        .collect();
    assert_eq!(marked, "once, at the end of the sale");
    shots(&mut app, "plan-quote");
}

fn planning() -> AppState {
    let mut state = live();
    three_question_plan(&mut state);
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Plan".into(),
        version: 1,
        content: Some("## Totals\n\nSales only.".into()),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn act(state: &mut AppState, action: impl Into<UiAction>) -> Vec<ApiCommand> {
    state
        .apply_action(action.into())
        .into_iter()
        .chain(state.take_effects())
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .filter(|command| command.request().mutating)
        .collect()
}

fn typed(state: &mut AppState, text: &str) {
    act(
        state,
        ArtifactsAction::Edit {
            artifact_id: "spec".into(),
            text: text.into(),
        },
    );
}

fn approve() -> UiAction {
    UiAction::ApproveDecision {
        decision_id: "odec_3".into(),
    }
}

#[test]
fn the_plan_is_edited_in_the_card_with_a_live_preview_and_cancelled() {
    let mut app = harness(planning());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-edit" },
            { "op": "assert_node", "test_id": "plan-editor" },
            { "op": "assert_absent", "test_id": "plan-edit" },
            { "op": "click", "test_id": "artifact:spec" },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "Refunds round too." },
            { "op": "click", "test_id": "plan-edit-preview-toggle" },
            { "op": "assert_node", "test_id": "artifact-split" },
            { "op": "assert_node", "test_id": "artifact-edit-state", "label_contains": "Unsaved" }
        ]),
    );
    assert!(app.state().is_artifact_dirty("spec"));
    assert!(app.state().artifact_save_shortcut().is_some());
    shots(&mut app, "plan-edit");
    run(
        &mut app,
        json!([
            { "op": "set_theme", "theme": "Dark" },
            { "op": "click", "test_id": "plan-edit-cancel" },
            { "op": "assert_absent", "test_id": "plan-editor" },
            { "op": "click", "test_id": "plan-edit" },
            { "op": "click", "test_id": "artifact:spec" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "plan-editor" }
        ]),
    );
    assert!(!app.state().is_artifact_dirty("spec"));
}

#[test]
fn approving_with_unsaved_plan_text_is_held_and_shows_the_editor() {
    let mut state = planning();
    typed(&mut state, "## Totals\n\nRefunds too.");
    state.plan_step = 4;
    assert_eq!(act(&mut state, approve()), vec![]);
    assert_eq!(state.plan_step, 0);
    assert_eq!(
        state.features.shell.toasts.last().unwrap().message,
        "Save or cancel your plan edits before approving"
    );
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "plan-editor" }]),
    );
}

#[test]
fn saving_the_plan_from_the_card_closes_the_editor() {
    let mut state = planning();
    act(&mut state, CardsAction::EditPlan("odec_3".into()));
    typed(&mut state, "## Totals\n\nRefunds too.");
    let sent = act(&mut state, ArtifactsAction::Save("spec".into()));
    let [command @ ApiCommand::Artifact(ArtifactCommand::Update { .. })] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert!(state.features.cards.plan_edit.is_some());
    let mut artifact = state.artifacts[0].clone();
    artifact.version = 2;
    artifact.content = Some("## Totals\n\nRefunds too.".into());
    state.apply_response(
        command,
        ApiResponse::Artifact(ArtifactReply::Update(Box::new(UpdateArtifactResponse {
            artifact,
            file_synced: false,
            file_sync_error: None,
        }))),
    );
    assert!(state.features.cards.plan_edit.is_none());
    assert!(!state.is_artifact_dirty("spec"));
}

#[test]
fn a_plan_revised_under_unsaved_text_is_only_overwritten_on_request() {
    let mut state = planning();
    act(&mut state, CardsAction::EditPlan("odec_3".into()));
    typed(&mut state, "## Totals\n\nMine.");
    state.artifacts[0].version = 2;
    state.artifacts[0].content = Some("## Totals\n\nTheirs.".into());
    assert_eq!(
        act(&mut state, ArtifactsAction::Save("spec".into())),
        vec![]
    );
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-conflict" },
            { "op": "assert_node", "test_id": "artifact-overwrite" },
            { "op": "click", "test_id": "artifact-discard-edits" },
            { "op": "assert_absent", "test_id": "artifact-conflict" },
            { "op": "assert_node", "test_id": "plan-editor" }
        ]),
    );
    assert_eq!(
        app.state().document_text("spec"),
        Some("## Totals\n\nTheirs.")
    );
    let sent = act(
        &mut state,
        ArtifactsAction::Document(DocumentAction::Overwrite("spec".into())),
    );
    assert!(
        matches!(
            sent.as_slice(),
            [ApiCommand::Artifact(ArtifactCommand::Update { .. })]
        ),
        "{sent:?}"
    );
}

#[test]
fn demo_catch_up_opens_closes_and_reopens_from_card_head() {
    let mut state = AppState::demo();
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-catch-up" },
            { "op": "assert_node", "test_id": "catch-up-last-seen" },
            { "op": "assert_node", "test_id": "catch-up-purpose" },
            { "op": "assert_node", "test_id": "catch-up-needs" },
            { "op": "click", "test_id": "catch-up-close" },
            { "op": "assert_absent", "test_id": "card-catch-up" },
            { "op": "click", "test_id": "card-catch-up-btn" },
            { "op": "assert_node", "test_id": "card-catch-up" }
        ]),
    );
}

#[test]
fn switching_to_an_unviewed_review_card_resets_scroll_to_top() {
    let long_summary = (1..=60)
        .map(|i| format!("- Review line {i}: verified behavior across the card deck."))
        .collect::<Vec<_>>()
        .join("\n");
    let mut state = live();
    state.tasks = vec![
        OrchTask {
            id: "otask_rev_1".into(),
            ticket_number: 1,
            project_id: Some("p1".into()),
            title: "First review".into(),
            status: OrchTaskStatus::Completed,
            changed_code: true,
            latest_summary: long_summary.clone(),
            ..Default::default()
        },
        OrchTask {
            id: "otask_rev_2".into(),
            ticket_number: 2,
            project_id: Some("p1".into()),
            title: "Second review".into(),
            status: OrchTaskStatus::Completed,
            changed_code: true,
            latest_summary: long_summary,
            ..Default::default()
        },
    ];
    state.artifacts = ["otask_rev_1", "otask_rev_2"]
        .map(|task_id| OrchArtifact {
            id: format!("tests-{task_id}"),
            task_id: task_id.into(),
            kind: "test_results".into(),
            ..Default::default()
        })
        .into();
    let mut app = harness(state);
    let initial = app.render_frame().unwrap();
    assert_eq!(initial.interaction.scroll("review-body").unwrap().offset.y, 0.0);

    app.scroll("review-body", 0.0, 400.0).unwrap();
    let scrolled = app.render_frame().unwrap();
    assert!(
        scrolled.interaction.scroll("review-body").unwrap().offset.y > 0.0,
        "expected first review card to scroll down"
    );

    run(&mut app, json!([{ "op": "click", "test_id": "deck-next" }]));
    let next_frame = app.render_frame().unwrap();
    assert_eq!(app.state().selected_deck_index, 1);
    assert_eq!(
        next_frame.interaction.scroll("review-body").unwrap().offset.y,
        0.0
    );
}

#[test]
fn switching_to_an_unviewed_plan_card_resets_scroll_to_top() {
    let long_plan = (1..=60)
        .map(|i| format!("Paragraph {i} describing the plan section in full detail.\n"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut state = live();
    state.tasks = vec![
        OrchTask {
            id: "otask_plan_1".into(),
            ticket_number: 1,
            project_id: Some("p1".into()),
            title: "First plan".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        },
        OrchTask {
            id: "otask_plan_2".into(),
            ticket_number: 2,
            project_id: Some("p1".into()),
            title: "Second plan".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        },
    ];
    state.decisions = vec![
        OrchDecision {
            id: "odec_plan_1".into(),
            task_id: "otask_plan_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            title: "First plan".into(),
            summary: "Plan one".into(),
            questions: vec![OrchDecisionQuestion {
                id: "q1".into(),
                prompt: "Proceed?".into(),
                options: vec![
                    OrchDecisionOption {
                        id: "yes".into(),
                        label: "Yes".into(),
                        ..Default::default()
                    },
                    OrchDecisionOption {
                        id: "no".into(),
                        label: "No".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            created_at: "2026-01-01T00:00:00Z".into(),
            ..Default::default()
        },
        OrchDecision {
            id: "odec_plan_2".into(),
            task_id: "otask_plan_2".into(),
            kind: "plan".into(),
            status: "pending".into(),
            title: "Second plan".into(),
            summary: "Plan two".into(),
            created_at: "2026-01-01T00:01:00Z".into(),
            ..Default::default()
        },
    ];
    state.artifacts = vec![
        OrchArtifact {
            id: "art_plan_1".into(),
            task_id: "otask_plan_1".into(),
            kind: "spec".into(),
            title: "Spec 1".into(),
            content: Some(long_plan.clone()),
            version: 1,
            ..Default::default()
        },
        OrchArtifact {
            id: "art_plan_2".into(),
            task_id: "otask_plan_2".into(),
            kind: "spec".into(),
            title: "Spec 2".into(),
            content: Some(long_plan),
            version: 1,
            ..Default::default()
        },
    ];
    let mut app = harness(state);
    app.scroll("plan-document", 0.0, 400.0).unwrap();
    let scrolled_y = app
        .render_frame()
        .unwrap()
        .interaction
        .scroll("plan-document")
        .unwrap()
        .offset
        .y;
    assert!(scrolled_y > 0.0, "expected first plan document to scroll down");

    run(&mut app, json!([{ "op": "click", "test_id": "deck-next" }]));
    let next_frame = app.render_frame().unwrap();
    assert_eq!(app.state().selected_deck_index, 1);
    assert_eq!(
        next_frame.interaction.scroll("plan-document").unwrap().offset.y,
        0.0
    );
}

#[test]
fn each_plan_decision_step_shows_its_own_subsection_context() {
    let mut state = live();
    three_question_plan(&mut state);
    let long_filler = "Rig hierarchy joints stay compact across LOD tiers. ".repeat(16);
    let spec_markdown = format!(
        "## Overview\n\nLow-poly villager rig plan.\n\n\
         ## Design\n\n\
         ### Proportion style\n\nHeight is 1.75 m. Three head-ratio candidates reuse the live preview.\n\n\
         ### Skeleton: 22 bones\n\n{long_filler}\n\n\
         ### Movement speed and gait\n\nVillagers stride cadence slows to 1.4 m/s with arm swing.\n\n\
         ### Missing clip triggers\n\nForage and build triggers stay stubbed until gameplay wires them.\n\n\
         ## Implementation\n\nShip the rig in two slices."
    );
    state.artifacts = vec![OrchArtifact {
        id: "spec_rig".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Villager rig spec".into(),
        content: Some(spec_markdown),
        ..Default::default()
    }];
    state.decisions[0].questions[0].prompt = "Which body style should the villager have?".into();
    state.decisions[0].questions[0].section_heading = Some("Proportion style".into());
    state.decisions[0].questions[1].prompt = "Villagers walk at 2.0 m/s. How should that look?".into();
    state.decisions[0].questions[1].section_heading = Some("Movement speed and gait".into());
    state.decisions[0].questions[2].prompt = "Forage and build have no trigger yet. How much to include?".into();
    state.decisions[0].questions[2].section_heading = Some("Missing clip triggers".into());
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-section-0", "label_contains": "Design · 3D" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Proportion style" },
            { "op": "assert_node", "test_id": "plan-anchored-context-body" }
        ]),
    );
    let step1_tree = anchored_context(&mut app);
    assert!(step1_tree.contains("Height is 1.75 m."), "{step1_tree}");
    assert!(!step1_tree.contains("Rig hierarchy joints"), "{step1_tree}");
    assert!(!step1_tree.contains("stride cadence"), "{step1_tree}");
    assert!(!step1_tree.contains("Forage and build triggers"), "{step1_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Movement speed and gait" },
            { "op": "assert_node", "test_id": "plan-anchored-context-body" }
        ]),
    );
    let step2_tree = anchored_context(&mut app);
    assert!(step2_tree.contains("stride cadence"), "{step2_tree}");
    assert!(!step2_tree.contains("Height is 1.75 m."), "{step2_tree}");
    assert!(!step2_tree.contains("Rig hierarchy joints"), "{step2_tree}");
    assert!(!step2_tree.contains("Forage and build triggers"), "{step2_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-step-discuss" }
        ]),
    );
    let side_chat_body = app
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Plan(PlanCommand::CreateSideChat { body, .. }) => Some(body),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert_eq!(side_chat_body.question_id.as_deref(), Some("q2"));
    assert_eq!(
        side_chat_body.section_heading.as_deref(),
        Some("Movement speed and gait")
    );

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-view-in-plan" },
            { "op": "assert_node", "test_id": "plan-section-0", "selected": true },
            { "op": "click", "test_id": "plan-return-to-decision" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Movement speed and gait" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Missing clip triggers" },
            { "op": "assert_node", "test_id": "plan-anchored-context-body" }
        ]),
    );
    let step3_tree = anchored_context(&mut app);
    assert!(step3_tree.contains("Forage and build triggers"), "{step3_tree}");
    assert!(!step3_tree.contains("Height is 1.75 m."), "{step3_tree}");
    assert!(!step3_tree.contains("stride cadence"), "{step3_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "click", "test_id": "decision-approve" }
        ]),
    );
    let answer = app.state().decisions[0].answer.clone().unwrap_or_default();
    for expected in [
        "[Section: Proportion style]",
        "[Section: Movement speed and gait]",
        "[Section: Missing clip triggers]",
    ] {
        assert!(answer.contains(expected), "{expected} missing from {answer}");
    }
}

#[test]
fn plan_decision_context_resolves_h4_breadcrumbs_and_parent_narrowing() {
    let mut state = live();
    three_question_plan(&mut state);
    let spec_markdown = "## Design\n\n\
        ### Rig layout\n\n\
        #### Shoulder twist\n\nUpper arm twist bone distributes 50% roll.\n\n\
        #### Foot roll\n\nAnkle pivot locks heel contact during walk cycles.\n\n\
        ### Movement speed and gait\n\nStride cycle tunes walk tempo to 1.4 m/s.\n\n\
        ### Clip triggers\n\nCombat and gather clips wait on animation events.";
    state.artifacts = vec![OrchArtifact {
        id: "spec_nested".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Nested rig spec".into(),
        content: Some(spec_markdown.into()),
        ..Default::default()
    }];
    state.decisions[0].questions[0].prompt = "Should shoulders use twist bones?".into();
    state.decisions[0].questions[0].section_heading = Some("Foot roll".into());
    state.decisions[0].questions[1].prompt = "How should walk stride tempo behave?".into();
    state.decisions[0].questions[1].section_heading = Some("Design".into());
    state.decisions[0].questions[2].prompt = "Wait on animation events?".into();
    state.decisions[0].questions[2].section_heading = Some("Design › Clip triggers".into());

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Foot roll" }
        ]),
    );
    let step1_tree = anchored_context(&mut app);
    assert!(step1_tree.contains("Ankle pivot locks heel contact"), "{step1_tree}");
    assert!(!step1_tree.contains("Upper arm twist bone"), "{step1_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Movement speed and gait" }
        ]),
    );
    let step2_tree = anchored_context(&mut app);
    assert!(step2_tree.contains("Stride cycle tunes walk tempo"), "{step2_tree}");
    assert!(!step2_tree.contains("Combat and gather clips"), "{step2_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-anchored-context", "label_contains": "Design › Clip triggers" }
        ]),
    );
    let step3_tree = anchored_context(&mut app);
    assert!(step3_tree.contains("Combat and gather clips"), "{step3_tree}");
    assert!(!step3_tree.contains("Stride cycle tunes walk tempo"), "{step3_tree}");
}

#[test]
fn cmd_clicking_a_plan_side_chat_quote_jumps_to_its_section() {
    let mut state = live();
    three_question_plan(&mut state);
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some(
            "## Design\n\nHigh-level overview paragraph.\n\n## Refunds\n\nRound at the end of the sale.\n"
                .into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let cmd = ApiCommand::Plan(PlanCommand::CreateSideChat {
        decision_id: "odec_3".into(),
        body: roger_protocol::CreatePlanSideChatBody {
            highlight_text: "Round at the end of the sale".into(),
            section_heading: Some("Refunds".into()),
            title: Some("Refunds".into()),
            question_id: None,
        },
    });
    state.apply_response(
        &cmd,
        ApiResponse::Plan(PlanReply::CreateSideChat(Box::new(
            roger_protocol::PlanSideChatResponse {
                side_chat: OrchPlanSideChat {
                    id: "side_1".into(),
                    decision_id: "odec_3".into(),
                    task_id: "otask_3".into(),
                    title: "Refunds".into(),
                    highlight_text: "Round at the end of the sale".into(),
                    section_heading: Some("Refunds".into()),
                    status: "open".into(),
                    ..Default::default()
                },
                artifact: None,
                decision: None,
            },
        ))),
    );
    let mut app = harness(state);
    app.set_viewport(Size::new(1680.0, 900.0));
    run(&mut app, json!([{ "op": "click", "test_id": "plan-section-0" }]));
    let before_tree = app.dump_tree().unwrap();
    assert!(before_tree.contains("High-level overview paragraph"), "{before_tree}");
    let frame = app.render_frame().unwrap();
    assert!(frame.ui_tree.find_by_test_id("plan-side-quote").is_none());

    let field_id = roger_state::fields::chat_field(&roger_protocol::StreamTarget::PlanSideChat {
        chat_id: "side_1".into(),
    });
    let composer_bounds = bounds(&mut app, &field_id);
    let pt = roger_core::Point::new(
        composer_bounds.x + 24.0,
        composer_bounds.y + composer_bounds.height / 2.0,
    );
    app.cmd_click_point(pt).unwrap();
    let after_tree = app.dump_tree().unwrap();
    assert!(after_tree.contains("Round at the end of the sale"), "{after_tree}");
    assert_eq!(
        app.state().features.chats.highlighted_quote.as_deref(),
        Some("Round at the end of the sale")
    );
}

#[test]
fn plan_side_chat_long_quote_seeds_compact_inline_quote_in_composer() {
    let mut state = live();
    three_question_plan(&mut state);
    let long_quote = "When a plan side chat quotes a lengthy section of the architecture specification, the quoted excerpt must stay compact inside the composer.";
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let cmd = ApiCommand::Plan(PlanCommand::CreateSideChat {
        decision_id: "odec_3".into(),
        body: roger_protocol::CreatePlanSideChatBody {
            highlight_text: long_quote.into(),
            section_heading: None,
            title: Some("Long quote".into()),
            question_id: None,
        },
    });
    state.apply_response(
        &cmd,
        ApiResponse::Plan(PlanReply::CreateSideChat(Box::new(
            roger_protocol::PlanSideChatResponse {
                side_chat: OrchPlanSideChat {
                    id: "side_long".into(),
                    decision_id: "odec_3".into(),
                    task_id: "otask_3".into(),
                    title: "Long quote".into(),
                    highlight_text: long_quote.into(),
                    section_heading: None,
                    status: "open".into(),
                    ..Default::default()
                },
                artifact: None,
                decision: None,
            },
        ))),
    );
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 900.0));
    let frame = app.render_frame().unwrap();
    assert!(frame.ui_tree.find_by_test_id("plan-side-quote").is_none());

    let key = roger_protocol::StreamTarget::PlanSideChat {
        chat_id: "side_long".into(),
    }
    .key();
    let draft = app
        .state()
        .features
        .chats
        .drafts
        .get(&key)
        .cloned()
        .unwrap_or_default();
    assert!(draft.starts_with("“When a plan side chat quotes"), "draft: {draft:?}");
    assert!(draft.contains("…”"), "expected truncated inline quote, got {draft:?}");
}

#[test]
fn cmd_clicking_an_inline_quote_in_a_plan_note_jumps_to_its_section() {
    let mut state = live();
    three_question_plan(&mut state);
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some(
            "## Design\n\nHigh-level overview paragraph.\n\n## Refunds\n\nRound at the end of the sale.\n"
                .into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.apply_action(
        roger_core::ChatsAction::Quote {
            field: "note:odec_3".into(),
            text: "Round at the end of the sale.".into(),
            at: None,
            region: Some("card-passage:decision:odec_3".into()),
        }
        .into(),
    );
    let mut app = harness(state);
    app.set_viewport(Size::new(1400.0, 900.0));
    run(&mut app, json!([{ "op": "click", "test_id": "plan-section-0" }]));
    let before_tree = app.dump_tree().unwrap();
    assert!(before_tree.contains("High-level overview paragraph"), "{before_tree}");

    let note_bounds = bounds(&mut app, "note:odec_3");
    let pt = roger_core::Point::new(
        note_bounds.x + 24.0,
        note_bounds.y + note_bounds.height / 2.0,
    );
    app.cmd_click_point(pt).unwrap();
    let after_tree = app.dump_tree().unwrap();
    assert!(after_tree.contains("Round at the end of the sale"), "{after_tree}");
    assert_eq!(
        app.state().features.chats.highlighted_quote.as_deref(),
        Some("Round at the end of the sale.")
    );
}

#[test]
fn cmd_clicking_a_quote_span_in_a_sent_side_chat_message_jumps_to_its_section() {
    let mut state = live();
    three_question_plan(&mut state);
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Refunds".into(),
        highlight_text: "Overview note".into(),
        section_heading: Some("Design".into()),
        status: "open".into(),
        messages: vec![OrchDecisionChatMessage {
            id: "m1".into(),
            role: "user".into(),
            content: "“Round at the end of the sale.” can we revisit this?".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some(
            "## Design\n\nHigh-level overview paragraph.\n\n## Refunds\n\nRound at the end of the sale.\n"
                .into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    app.set_viewport(Size::new(1680.0, 900.0));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-side-tab-side_1" },
            { "op": "assert_node", "test_id": "plan-section-0", "selected": true },
            { "op": "assert_node", "test_id": "plan-section-1", "selected": false }
        ]),
    );
    let frame = app.render_frame().unwrap();
    let quote_hit = frame
        .hit_regions
        .iter()
        .find(|h| match h.cmd_action.as_ref() {
            Some(UiAction::Feature(f)) => matches!(
                **f,
                roger_core::FeatureAction::Chats(roger_core::ChatsAction::JumpToQuote { .. })
            ),
            _ => false,
        })
        .expect("sent message quote span hit region");
    app.cmd_click_point(quote_hit.bounds.center()).unwrap();
    let after_tree = app.dump_tree().unwrap();
    assert!(after_tree.contains("Round at the end of the sale"), "{after_tree}");
    assert_eq!(
        app.state().features.chats.highlighted_quote.as_deref(),
        Some("Round at the end of the sale.")
    );
}

#[test]
fn plan_decision_step_scopes_inline_update_to_changed_section_and_links_to_plan() {
    let mut state = live();
    three_question_plan(&mut state);
    let base_spec = "## Architecture\n\n\
Keep the plan state in a single table.\n\n\
## Revision History\n\n\
Store plans using v1/v2 revision numbering.\n\n\
## Rollout\n\n\
Ship behind a workspace flag.";
    let updated_spec = "## Architecture\n\n\
Keep the plan state in a single table.\n\n\
## Revision History\n\n\
Store plans using a Git-style append-only commit history.\n\n\
## Rollout\n\n\
Ship behind a workspace flag.";
    state.artifacts = vec![OrchArtifact {
        id: "spec_scoped".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Storage spec".into(),
        content: Some(updated_spec.into()),
        version: 2,
        ..Default::default()
    }];
    state.decisions[0].questions[0].section_heading = Some("Architecture".into());
    state.decisions[0].questions[1].section_heading = Some("Rollout".into());
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "chat_q1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Commit history".into(),
        question_id: Some("q1".into()),
        status: "open".into(),
        applied_live: true,
        base_spec_snapshot: Some(base_spec.into()),
        edits: vec![OrchPlanSideChatEdit {
            id: "ed_rev".into(),
            summary: "Replace v1/v2 revision numbering with a Git-style append-only commit history"
                .into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Revision History".into()),
                before: "v1/v2 revision numbering".into(),
                after: "Git-style append-only commit history".into(),
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.features.cards.inline_plan_view.insert(
        "odec_3".into(),
        roger_core::InlinePlanViewMode::Clean,
    );
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-open-decision-0" },
            { "op": "assert_absent", "test_id": "plan-question-updated-q1" },
            {
                "op": "assert_node",
                "test_id": "plan-question-plan-updated-q1",
                "label_contains": "Plan updated · Revision History"
            },
            { "op": "click", "test_id": "plan-question-plan-updated-q1" },
            {
                "op": "assert_node",
                "test_id": "plan-return-to-decision",
                "label_contains": "Return to Decision 1"
            }
        ]),
    );
    assert_eq!(app.state().plan_step, 0);
    assert_eq!(
        app.state().inline_plan_view("odec_3"),
        roger_core::InlinePlanViewMode::Diff
    );
    let plan_tree = app.dump_tree().unwrap();
    assert!(
        plan_tree.contains("Git-style append-only commit history"),
        "{plan_tree}"
    );
}

#[test]
fn plan_decision_step_updated_inline_badge_toggles_inspectable_diff_summary() {
    let mut state = live();
    three_question_plan(&mut state);
    let base_spec = "## Architecture\n\n\
Keep the plan state in a single table.\n\n\
## Rollout\n\n\
Every workspace enters a 30-day mandatory migration window.";
    let updated_spec = "## Architecture\n\n\
Keep the plan state in a single table.\n\n\
## Rollout\n\n\
Every workspace can join a 7-day opt-in preview.";
    state.artifacts = vec![OrchArtifact {
        id: "spec_inspect".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Rollout spec".into(),
        content: Some(updated_spec.into()),
        version: 2,
        ..Default::default()
    }];
    state.decisions[0].questions[0].section_heading = Some("Architecture".into());
    state.decisions[0].questions[1].section_heading = Some("Rollout".into());
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "chat_q2".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Shorten rollout".into(),
        question_id: Some("q2".into()),
        section_heading: Some("Rollout".into()),
        status: "open".into(),
        applied_live: true,
        base_spec_snapshot: Some(base_spec.into()),
        edits: vec![OrchPlanSideChatEdit {
            id: "ed_rollout".into(),
            summary: "Switch migration window to 7-day opt-in preview".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Rollout".into()),
                before: "30-day mandatory migration window".into(),
                after: "7-day opt-in preview".into(),
            }],
            question_updates: vec![OrchPlanQuestionUpdate {
                op: "update".into(),
                id: Some("q2".into()),
                prompt: Some("Should workspaces opt into the 7-day preview?".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-open-decision-0" },
            { "op": "assert_absent", "test_id": "plan-question-updated-q1" },
            { "op": "assert_absent", "test_id": "plan-question-plan-updated-q1" },
            { "op": "click", "test_id": "plan-open-decision-1" },
            {
                "op": "assert_node",
                "test_id": "plan-question-updated-q2",
                "label_contains": "Updated inline"
            },
            { "op": "assert_absent", "test_id": "plan-question-diff-q2" },
            { "op": "click", "test_id": "plan-question-updated-q2" },
            { "op": "assert_node", "test_id": "plan-question-diff-q2" },
            { "op": "assert_node", "test_id": "plan-question-diff-view-plan-q2" },
            { "op": "assert_node", "test_id": "plan-question-diff-open-chat-q2" }
        ]),
    );
    let open_tree = app.dump_tree().unwrap();
    assert!(
        open_tree.contains("Switch migration window to 7-day opt-in preview"),
        "{open_tree}"
    );
    assert!(open_tree.contains("Decision updated: Prompt"), "{open_tree}");
    assert!(
        open_tree.contains("30-day mandatory migration window"),
        "{open_tree}"
    );
    assert!(open_tree.contains("7-day opt-in preview"), "{open_tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-question-updated-q2" },
            { "op": "assert_absent", "test_id": "plan-question-diff-q2" },
            { "op": "click", "test_id": "plan-question-updated-q2" },
            { "op": "click", "test_id": "plan-question-diff-view-plan-q2" },
            {
                "op": "assert_node",
                "test_id": "plan-return-to-decision",
                "label_contains": "Return to Decision 2"
            }
        ]),
    );
    assert_eq!(app.state().plan_step, 0);
}

#[test]
fn decision_card_wraps_option_descriptions_and_reuses_bottom_note_for_something_else() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "task-dec-ui".into(),
        title: "Container width".into(),
        status: OrchTaskStatus::NeedsDecision,
        ..Default::default()
    }];
    let long_desc = "Keep the current 1680px centered container and ambient Orbit starfield/glow across all views without shifting any existing breakpoints or collapsing the inspector panel.";
    state.decisions = vec![OrchDecision {
        id: "dec-ui-1".into(),
        task_id: "task-dec-ui".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Layout container width".into(),
        question: "How should wide screens frame the workspace?".into(),
        options: vec![
            OrchDecisionOption {
                id: "opt_a".into(),
                label: "Keep 1680px container".into(),
                description: Some(long_desc.into()),
                recommended: true,
                terminal_command: None,
                routing: None,
            },
            OrchDecisionOption {
                id: "opt_b".into(),
                label: "Full bleed".into(),
                description: Some(
                    "Keep the ambient Orbit starfield/glow subtle while letting content fill the entire viewport width on ultrawide monitors."
                        .into(),
                ),
                recommended: false,
                terminal_command: None,
                routing: None,
            },
        ],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    app.set_viewport(Size::new(1100.0, 820.0));
    let frame = app.render_frame().unwrap();
    let option = frame
        .ui_tree
        .find_by_test_id("option-dec-ui-1-opt_a")
        .expect("option row");
    let option_right = option.bounds.x + option.bounds.width;
    let mut saw_desc = false;
    let mut stack = vec![option];
    while let Some(node) = stack.pop() {
        let node_right = node.bounds.x + node.bounds.width;
        assert!(
            node_right <= option_right + 0.5,
            "child {:?} ({:?}) overflowed option right edge: {} > {}",
            node.role,
            node.label,
            node_right,
            option_right
        );
        if node.label.contains("Keep the current 1680px") {
            saw_desc = true;
            assert!(
                node.bounds.height > 24.0,
                "expected long option description to wrap onto multiple lines, got height {}",
                node.bounds.height
            );
        }
        stack.extend(
            node.children
                .iter()
                .filter_map(|&id| frame.ui_tree.get(id)),
        );
    }
    assert!(saw_desc, "long description node should be present in option row");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-dec-ui-1-other" },
            { "op": "assert_absent", "test_id": "decision-custom-input" },
            { "op": "assert_focus", "test_id": "note:dec-ui-1" }
        ]),
    );
    let tree = app.dump_tree().unwrap();
    assert!(
        tree.contains("Write your custom answer for this decision…"),
        "expected bottom note placeholder to update for Something else:\n{tree}"
    );

    run(
        &mut app,
        json!([
            { "op": "type_text", "text": "Use 1440px max-width with subtle glow" },
            { "op": "click", "test_id": "decision-approve" }
        ]),
    );
    let decision = &app.state().decisions[0];
    assert_eq!(decision.outcome.as_deref(), Some("approved"));
    assert_eq!(
        decision.answer.as_deref(),
        Some("Use 1440px max-width with subtle glow")
    );
}

#[test]
fn plan_inline_diff_renders_markdown_formatting_without_raw_markers() {
    let mut state = live();
    three_question_plan(&mut state);
    let base_spec = "## Cleanup Plan\n\n\
Reclaim **~79.6–82.1 GB** from `100.87.244.99` via *optional* `git worktree remove` in `target/` per [cleanup guide](https://example.com/cleanup).\n\n\
- Prune **stale** branches in `target/`.\n\n\
| Step | Command |\n| --- | --- |\n| Prune | `git worktree remove` |";
    let updated_spec = "## Cleanup Plan\n\n\
Reclaim **~85.0 GB** from `100.87.244.99` via *required* `git worktree prune` in `target/` per [cleanup guide](https://example.com/cleanup).\n\n\
- Prune **orphaned** branches in `target/`.\n\n\
| Step | Command |\n| --- | --- |\n| Prune | `git worktree prune` |";
    state.artifacts = vec![OrchArtifact {
        id: "spec_md_diff".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Cleanup spec".into(),
        content: Some(updated_spec.into()),
        version: 2,
        ..Default::default()
    }];
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "pill_md".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Tighten cleanup numbers".into(),
        section_heading: Some("Cleanup Plan".into()),
        status: "open".into(),
        applied_live: true,
        base_spec_snapshot: Some(base_spec.into()),
        edits: vec![OrchPlanSideChatEdit {
            id: "ed_md".into(),
            summary: "Update reclaim estimate and command".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Cleanup Plan".into()),
                before: "**~79.6–82.1 GB**".into(),
                after: "**~85.0 GB**".into(),
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-inline-view-diff" },
            { "op": "click", "test_id": "plan-inline-view-diff" }
        ]),
    );
    shots(&mut app, "plan-inline-diff-markdown");

    let frame = app.render_frame().unwrap();
    let rich_texts: Vec<_> = frame
        .paint_list
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .collect();

    let diff_para = rich_texts
        .iter()
        .find(|rt| {
            let full: String = rt.spans.iter().map(|s| s.text.as_str()).collect();
            full.contains("Reclaim") && full.contains("100.87.244.99")
        })
        .expect("inline diff paragraph should render as RichText");

    let full_text: String = diff_para.spans.iter().map(|s| s.text.as_str()).collect();
    assert!(
        !full_text.contains("**")
            && !full_text.contains('`')
            && !full_text.contains("*optional*")
            && !full_text.contains("*required*")
            && !full_text.contains("]("),
        "raw markdown syntax leaked into inline diff: {full_text:?}"
    );

    assert!(
        diff_para.spans.iter().any(|s| {
            s.text.contains("~79.6–82.1")
                && s.weight == roger_core::FontWeight::SemiBold
                && s.strike
                && s.chip.is_some()
        }),
        "removed bold span should stay SemiBold with strike and chip: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para.spans.iter().any(|s| {
            s.text.contains("~85.0")
                && s.weight == roger_core::FontWeight::SemiBold
                && !s.strike
                && s.chip.is_some()
        }),
        "added bold span should stay SemiBold with green chip: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para
            .spans
            .iter()
            .any(|s| s.text == "100.87.244.99" && s.font == roger_core::FontKind::Mono),
        "unchanged inline code should render in monospace: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para.spans.iter().any(|s| {
            s.text == "git worktree remove"
                && s.font == roger_core::FontKind::Mono
                && s.strike
                && s.chip.is_some()
        }),
        "removed inline code should render in monospace with strike and chip: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para.spans.iter().any(|s| {
            s.text == "git worktree prune"
                && s.font == roger_core::FontKind::Mono
                && !s.strike
                && s.chip.is_some()
        }),
        "added inline code should render in monospace with chip: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para
            .spans
            .iter()
            .any(|s| s.text == "target/" && s.font == roger_core::FontKind::Mono),
        "unchanged target/ inline code should render in monospace: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para
            .spans
            .iter()
            .any(|s| s.text == "optional" && s.italic && s.strike),
        "removed italic span should stay italic with strike: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para
            .spans
            .iter()
            .any(|s| s.text == "required" && s.italic && !s.strike && s.chip.is_some()),
        "added italic span should stay italic with chip: {:?}",
        diff_para.spans
    );
    assert!(
        diff_para.spans.iter().any(|s| {
            s.text.contains("cleanup guide")
                && s.underline
                && s.href.as_deref() == Some("https://example.com/cleanup")
        }),
        "link span should stay underlined with href: {:?}",
        diff_para.spans
    );

    let diff_bullet = rich_texts
        .iter()
        .find(|rt| {
            let full: String = rt.spans.iter().map(|s| s.text.as_str()).collect();
            full.contains("Prune") && full.contains("branches")
        })
        .expect("bullet inline diff should render as RichText");
    let bullet_text: String = diff_bullet.spans.iter().map(|s| s.text.as_str()).collect();
    assert!(
        !bullet_text.contains("**") && !bullet_text.contains('`'),
        "raw markdown leaked into bullet diff: {bullet_text:?}"
    );
}

#[test]
fn plan_inline_diff_diffs_fenced_code_blocks_line_by_line() {
    let mut state = live();
    three_question_plan(&mut state);
    let base_spec = "\
## Overview

```rust
pub struct MatchState {
    pub id: u64,
    pub civ: Civ,
    pub map_seed: u32,
    pub wood: u32,
    pub food: u32,
    pub gold: u32,
    pub stone: u32,
    pub population: u32,
    pub max_population: u32,
    pub villagers: u32,
    pub idle_villagers: u32,
    pub military: u32,
    pub score: u32,
    pub tc_hp: u32,
    pub age: u8,
}
```
";
    let updated_spec = "\
## Overview

```rust
pub struct MatchState {
    pub id: u64,
    pub civ: Civilization,
    pub map_seed: u32,
    pub wood: u32,
    pub food: u32,
    pub gold: u32,
    pub stone: u32,
    pub population: u32,
    pub max_population: u32,
    pub villagers: u32,
    pub idle_villagers: u32,
    pub military: u32,
    pub score: u32,
    pub town_center_health: u32,
    pub age: u8,
}
```
";
    state.artifacts = vec![OrchArtifact {
        id: "spec_code_diff".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        title: "Game state spec".into(),
        content: Some(updated_spec.into()),
        version: 2,
        ..Default::default()
    }];
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "pill_code".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Rename Civ and tc_hp".into(),
        section_heading: Some("Overview".into()),
        status: "open".into(),
        applied_live: true,
        base_spec_snapshot: Some(base_spec.into()),
        edits: vec![OrchPlanSideChatEdit {
            id: "ed_code".into(),
            summary: "Rename Civ and tc_hp".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Overview".into()),
                before: "pub civ: Civ,".into(),
                after: "pub civ: Civilization,".into(),
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 1400.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-inline-view-diff" },
            { "op": "click", "test_id": "plan-inline-view-diff" }
        ]),
    );
    shots(&mut app, "plan-inline-diff-code");

    let collect_text = |commands: &[PaintCommand]| -> Vec<String> {
        commands
            .iter()
            .filter_map(|cmd| match cmd {
                PaintCommand::Text { text, .. } => Some(text.clone()),
                PaintCommand::RichText { text, .. } => {
                    Some(text.spans.iter().map(|s| s.text.as_str()).collect())
                }
                _ => None,
            })
            .collect()
    };

    let frame = app.render_frame().unwrap();
    let painted_lines = collect_text(&frame.paint_list.commands);

    assert!(
        painted_lines.iter().any(|t| t == "rust"),
        "expected language header 'rust' in code diff: {painted_lines:?}"
    );
    assert!(
        !painted_lines.iter().any(|t| t.contains("```")),
        "fence lines should not be rendered as code diff lines: {painted_lines:?}"
    );
    assert_eq!(
        painted_lines.iter().filter(|t| t.as_str() == "-").count(),
        2,
        "expected exactly 2 removed markers, not whole-block replacement: {painted_lines:?}"
    );
    assert_eq!(
        painted_lines.iter().filter(|t| t.as_str() == "+").count(),
        2,
        "expected exactly 2 added markers, not whole-block replacement: {painted_lines:?}"
    );
    assert_eq!(
        painted_lines
            .iter()
            .filter(|t| t.contains("pub struct MatchState {"))
            .count(),
        1,
        "unchanged context line should appear once: {painted_lines:?}"
    );
    assert!(
        painted_lines
            .iter()
            .any(|t| t.contains("unchanged lines")),
        "expected long unchanged middle run to collapse: {painted_lines:?}"
    );
    assert!(
        !painted_lines.iter().any(|t| t.contains("pub population: u32,")),
        "collapsed middle line should be hidden before expanding: {painted_lines:?}"
    );

    let tree = app.dump_tree().unwrap();
    let expand_id = tree
        .lines()
        .find_map(|line| {
            let start = line.find("[id=plan-inline-code-expand-")?;
            let rest = &line[start + 4..];
            let end = rest.find(']')?;
            Some(rest[..end].to_string())
        })
        .expect("expected expand button test_id in tree");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": expand_id }
        ]),
    );
    let expanded_frame = app.render_frame().unwrap();
    let expanded_lines = collect_text(&expanded_frame.paint_list.commands);
    assert!(
        expanded_lines
            .iter()
            .any(|t| t.contains("pub population: u32,")),
        "expected collapsed context line to appear after expanding: {expanded_lines:?}"
    );
}

fn anchored_context(app: &mut TestHarness<impl ViewRenderer>) -> String {
    let tree = app.dump_tree().unwrap();
    let depth = |line: &str| line.len() - line.trim_start().len();
    let mut lines = tree
        .lines()
        .skip_while(|line| !line.contains("[id=plan-anchored-context]"));
    let head = lines.next().expect("the anchored plan section");
    let inside = lines.take_while(|line| depth(line) > depth(head));
    std::iter::once(head).chain(inside).collect::<Vec<_>>().join("\n")
}

fn painted_text(app: &mut TestHarness<impl ViewRenderer>, needle: &str) -> Option<roger_core::Rect> {
    let frame = app.render_frame().unwrap();
    frame.paint_list.commands.iter().find_map(|command| match command {
        PaintCommand::RichText { text, bounds, .. }
            if text.spans.iter().any(|span| span.text.contains(needle)) =>
        {
            Some(*bounds)
        }
        _ => None,
    })
}

#[test]
fn a_plan_decision_opens_inline_and_collapses_to_its_answer_once_picked() {
    let mut state = live();
    three_question_plan(&mut state);
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some("## Overview\n\nRound till totals once.".into()),
        ..Default::default()
    }];
    let prompts = ["Where should rounding live?", "Keep pennies?", "Round refunds too?"];
    for (question, prompt) in state.decisions[0].questions.iter_mut().zip(prompts) {
        question.prompt = prompt.into();
    }
    let mut app = harness(state);

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-open-decision-0", "selected": false },
            { "op": "assert_absent", "test_id": "option-odec_3-q1_b" },
            { "op": "assert_absent", "test_id": "plan-step-1" },
            { "op": "assert_node", "test_id": "plan-step-4", "label_contains": "Approve" }
        ]),
    );
    shots(&mut app, "plan-decisions-unanswered");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-open-decision-0" },
            { "op": "assert_node", "test_id": "plan-open-decision-0", "selected": true },
            { "op": "assert_node", "test_id": "option-odec_3-q1_b" },
            { "op": "assert_node", "test_id": "plan-note-dock" }
        ]),
    );
    shots(&mut app, "plan-decisions-expanded");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-odec_3-q1_b" },
            { "op": "assert_absent", "test_id": "option-odec_3-q1_b" },
            { "op": "assert_node", "test_id": "plan-open-decision-0", "label_contains": "Answer: Change it" }
        ]),
    );
    shots(&mut app, "plan-decisions-answered");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-open-decision-0" },
            { "op": "click", "test_id": "option-odec_3-q1_a" },
            { "op": "assert_node", "test_id": "plan-open-decision-0", "label_contains": "Answer: Keep it" },
            { "op": "click", "test_id": "decision-next-step" },
            { "op": "assert_node", "test_id": "plan-open-decision-1", "selected": true },
            { "op": "click", "test_id": "plan-open-decision-1" },
            { "op": "assert_node", "test_id": "plan-open-decision-1", "selected": false }
        ]),
    );
    assert_eq!(app.state().plan_step, 0);
}

fn note_bar_paint(app: &mut TestHarness<impl ViewRenderer>, dock: &str) -> Vec<String> {
    let area = bounds(app, dock);
    let frame = app.render_frame().unwrap();
    frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::Rect {
                bounds,
                radii,
                fill,
                border,
                shadow,
            } if bounds.y >= area.y - 0.5
                && bounds.y + bounds.height <= area.y + area.height + 0.5
                && bounds.x >= area.x - 0.5
                && bounds.x + bounds.width <= area.x + area.width + 0.5 =>
            {
                Some(format!(
                    "{:.2},{:.2} {:.0}x{:.0} {radii:?} {fill:?} {border:?} {shadow:?}",
                    bounds.x - area.x,
                    bounds.y - area.y,
                    bounds.width,
                    bounds.height,
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_plan_card_note_bar_is_painted_like_the_decision_card_note_bar() {
    let mut plan = live();
    three_question_plan(&mut plan);
    let mut decision = plan.clone();
    decision.decisions[0].kind = "decision".into();
    decision.decisions[0].questions.clear();

    let styles = |state: AppState, dock: &str, step: usize| {
        let mut app = harness(state);
        app.state_mut().apply_action(UiAction::SetPlanStep(step));
        let idle = note_bar_paint(&mut app, dock);
        run(&mut app, json!([{ "op": "click", "test_id": "note:odec_3" }]));
        shots(&mut app, &format!("note-bar-{dock}-{step}"));
        let focused = note_bar_paint(&mut app, dock);
        assert_ne!(idle, focused, "{dock} shows no focus state");
        (idle, focused)
    };

    let expected = styles(decision, "decision-note-dock", 0);
    for step in [0, 4] {
        assert_eq!(
            styles(plan.clone(), "plan-note-dock", step),
            expected,
            "plan step {step}"
        );
    }
}

const WIREFRAME_END: &str = "|END";

fn wireframe(columns: usize) -> String {
    let edge = format!("+{}+", "-".repeat(columns));
    let body = format!("| Till{}{WIREFRAME_END}", " ".repeat(columns - 8));
    format!("```text\n{edge}\n{body}\n{edge}\n```")
}

fn side_chat_between_side_cards(reply: String) -> AppState {
    let mut state = live();
    three_question_plan(&mut state);
    state.now_ms = 1_800_000_000_000;
    state.linear_issues = vec![serde_json::from_value(json!({
        "id": "l1", "identifier": "ORC-9", "title": "Add pagination", "priority": 2,
        "url": "https://linear.app/orchard/issue/ORC-9",
        "state": { "name": "Todo", "type": "unstarted" }
    }))
    .unwrap()];
    state.features.linear.loaded_at_ms = state.now_ms;
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_w".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Mocks".into(),
        status: "open".into(),
        messages: vec![OrchDecisionChatMessage {
            id: "w1".into(),
            role: "assistant".into(),
            content: reply,
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some("## Totals\n\nSales only.".into()),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn open_side_chat(state: AppState, width: f32) -> TestHarness<impl ViewRenderer> {
    let mut app = harness(state);
    app.set_viewport(Size::new(width, 1000.0));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-side-tab-side_w" },
            { "op": "wait", "seconds": 0.6 }
        ]),
    );
    app
}

fn assert_clear_of_side_cards(app: &mut TestHarness<impl ViewRenderer>) -> roger_core::Rect {
    let card = bounds(app, "active-deck-card");
    let frame = app.render_frame().unwrap();
    let mut found = 0;
    for id in ["linear-pane", "threads-sidebar"] {
        let Some(side) = frame.ui_tree.find_by_test_id(id) else {
            continue;
        };
        let side = side.bounds;
        found += 1;
        assert!(
            card.x + card.width <= side.x || side.x + side.width <= card.x,
            "card {card:?} overlaps {id} {side:?}"
        );
    }
    assert!(found > 0, "no side cards on screen");
    card
}

#[test]
fn a_wide_side_chat_grows_the_card_up_to_the_side_cards_and_no_further() {
    for width in [1280.0, 1680.0, 2560.0] {
        let narrow_reply = "Refunds would follow the sale.".to_string();
        let mut app = open_side_chat(side_chat_between_side_cards(narrow_reply), width);
        let resting = assert_clear_of_side_cards(&mut app);

        let reply = format!(
            "{}\n\n| Screen | State | Owner |\n| --- | --- | --- |\n| Checkout | Rounded | Till |",
            wireframe(70)
        );
        let mut app = open_side_chat(side_chat_between_side_cards(reply), width);
        shots(&mut app, &format!("side-chat-wide-{width}"));
        let card = assert_clear_of_side_cards(&mut app);
        let view = bounds(&mut app, "plan-side:side_w-msg-w1/0/view");
        let content = bounds(&mut app, "plan-side:side_w-msg-w1/0/content");
        let side = bounds(&mut app, "plan-split-side");
        let plan = bounds(&mut app, "plan-split-main");
        assert!(card.width >= resting.width, "{card:?} {resting:?}");
        assert!(plan.width >= 477.0 || plan.y < side.y, "{plan:?} {side:?}");
        if width >= 2560.0 {
            assert!(content.width <= view.width, "{content:?} {view:?}");
            assert!(card.width > resting.width, "{card:?} {resting:?}");
        } else if content.width > view.width {
            let dock = bounds(&mut app, "threads-sidebar");
            assert!(dock.x - (card.x + card.width) <= 40.0, "{card:?} {dock:?}");
        }
        assert!(side.x + side.width <= card.x + card.width, "{side:?} {card:?}");
    }
}

#[test]
fn a_code_line_wider_than_all_the_room_scrolls_sideways_inside_the_side_chat() {
    let mut app = open_side_chat(side_chat_between_side_cards(wireframe(240)), 1680.0);
    let card = assert_clear_of_side_cards(&mut app);
    let dock = bounds(&mut app, "threads-sidebar");
    assert!(dock.x - (card.x + card.width) <= 40.0, "{card:?} {dock:?}");
    let view = "plan-side:side_w-msg-w1/0/view";
    let before = bounds(&mut app, "plan-side:side_w-msg-w1/0/content");
    assert!(before.width > bounds(&mut app, view).width, "{before:?}");
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": view, "dx": 200.0, "dy": 0.0 }]),
    );
    let after = bounds(&mut app, "plan-side:side_w-msg-w1/0/content");
    assert!(after.x < before.x, "{before:?} {after:?}");
}

#[test]
fn a_table_word_too_long_for_the_side_chat_stays_inside_it() {
    let token = "till".repeat(60);
    let reply = format!("| Key | Value |\n| --- | --- |\n| {token} | 1 |");
    let mut app = open_side_chat(side_chat_between_side_cards(reply), 1280.0);
    assert_clear_of_side_cards(&mut app);
    shots(&mut app, "side-chat-long-word");
    let table = "plan-side-wide:side_w/table-0";
    let area = bounds(&mut app, table);
    let side = bounds(&mut app, "plan-split-side");
    assert!(area.x + area.width <= side.x + side.width, "{area:?} {side:?}");
    let before = cell_x(&mut app, "till");
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": table, "dx": 200.0, "dy": 0.0 }]),
    );
    let after = cell_x(&mut app, "till");
    assert!(after < before, "{before} {after}");
}

fn cell_x(app: &mut TestHarness<impl ViewRenderer>, starts: &str) -> f32 {
    let frame = app.render_frame().unwrap();
    frame
        .paint_list
        .commands
        .iter()
        .find_map(|command| match command {
            PaintCommand::RichText { bounds, text, .. } => text
                .spans
                .iter()
                .any(|span| span.text.starts_with(starts))
                .then_some(bounds.x),
            _ => None,
        })
        .unwrap()
}

#[test]
fn decision_card_terminal_options_show_open_terminal_and_target_task_machine() {
    use roger_protocol::{
        DecisionCommand, OrchEvent, RunCommand, TerminalCard, TerminalCardOrigin,
        TerminalCardStatus, TerminalCardUpdate, TerminalTarget,
    };

    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_aoes_505".into(),
        title: "Upload mapgen.pack and configure Vercel env".into(),
        status: OrchTaskStatus::NeedsDecision,
        node_id: Some("wkr_omarchy".into()),
        node_name: Some("omarchy".into()),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "dec_aoes_505".into(),
        task_id: "otask_aoes_505".into(),
        kind: "decision".into(),
        status: "pending".into(),
        title: "Need Vercel auth & storage destination".into(),
        question: "How should we authenticate and link Vercel?".into(),
        options: vec![
            OrchDecisionOption {
                id: "opt_vercel_login".into(),
                label: "Run `npx vercel login` in my terminal".into(),
                description: Some("Authenticate interactively via `npx vercel login`.".into()),
                recommended: true,
                terminal_command: None,
                routing: None,
            },
            OrchDecisionOption {
                id: "opt_gh_login".into(),
                label: "Authenticate GitHub CLI".into(),
                description: Some("Sign in on the worker.".into()),
                recommended: false,
                terminal_command: Some("gh auth login".into()),
                routing: None,
            },
            OrchDecisionOption {
                id: "opt_token".into(),
                label: "Use a `VERCEL_TOKEN` / project details".into(),
                description: Some("Share `VERCEL_TOKEN` in the environment.".into()),
                recommended: false,
                terminal_command: None,
                routing: None,
            },
            OrchDecisionOption {
                id: "opt_pause".into(),
                label: "Pause — I'll do it manually".into(),
                description: Some("Stop here and leave setup to you.".into()),
                recommended: false,
                terminal_command: None,
                routing: None,
            },
        ],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "option-terminal-dec_aoes_505-opt_vercel_login" },
            { "op": "assert_node", "test_id": "option-terminal-dec_aoes_505-opt_gh_login" },
            { "op": "assert_absent", "test_id": "option-terminal-dec_aoes_505-opt_token" },
            { "op": "assert_absent", "test_id": "option-terminal-dec_aoes_505-opt_pause" },
            { "op": "click", "test_id": "option-dec_aoes_505-opt_vercel_login" },
            { "op": "assert_node", "test_id": "decision-approve", "label_contains": "Confirm & open terminal" }
        ]),
    );
    shots(&mut app, "decision-terminal-option");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-dec_aoes_505-opt_token" },
            { "op": "assert_node", "test_id": "decision-approve", "label_contains": "Confirm choice" },
            { "op": "click", "test_id": "option-terminal-dec_aoes_505-opt_vercel_login" }
        ]),
    );
    let effects = app.take_effects();
    let created = effects
        .iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => match command.as_ref() {
                roger_protocol::ApiCommand::Run(RunCommand::CreateTerminalCard { body }) => {
                    Some(body)
                }
                _ => None,
            },
            _ => None,
        })
        .expect("clicking Open terminal should request CreateTerminalCard");
    assert_eq!(
        created.target,
        TerminalTarget::Worker {
            node_id: "wkr_omarchy".into()
        }
    );
    assert_eq!(created.command.as_deref(), Some("npx vercel login"));
    assert_eq!(created.source_task_id.as_deref(), Some("otask_aoes_505"));
    assert!(created.open_in_deck);
    assert!(created.start_immediately);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-dec_aoes_505-opt_vercel_login" },
            { "op": "click", "test_id": "decision-approve" }
        ]),
    );
    let resolve_effects = app.take_effects();
    let resolved = resolve_effects
        .iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => match command.as_ref() {
                roger_protocol::ApiCommand::Decision(DecisionCommand::Resolve {
                    decision_id,
                    body,
                }) => Some((decision_id, body)),
                _ => None,
            },
            _ => None,
        })
        .expect("confirming decision should dispatch DecisionCommand::Resolve");
    assert_eq!(resolved.0, "dec_aoes_505");
    assert_eq!(resolved.1.option_id.as_deref(), Some("opt_vercel_login"));

    app.state_mut().apply_orch_event(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: "tcard-omarchy-1".into(),
                card: Some(Box::new(TerminalCard {
                    id: "tcard-omarchy-1".into(),
                    target: TerminalTarget::Worker {
                        node_id: "wkr_omarchy".into(),
                    },
                    machine_name: "omarchy".into(),
                    reason: "Run `npx vercel login` in my terminal".into(),
                    command: Some("npx vercel login".into()),
                    source_task_id: Some("otask_aoes_505".into()),
                    source_title: Some("Upload mapgen.pack and configure Vercel env".into()),
                    state: TerminalCardStatus::Live {
                        terminal_id: "term-omarchy-1".into(),
                    },
                    origin: TerminalCardOrigin::Agent,
                    ..Default::default()
                })),
            },
        },
    );

    let selected = app
        .state()
        .selected_deck_card()
        .expect("live terminal card should be selected in Card Deck");
    assert_eq!(selected.id, "terminal_card:tcard-omarchy-1");
}

fn gift_wrap_plan() -> AppState {
    let mut state = live();
    three_question_plan(&mut state);
    state.tasks[0].work_key = Some("TILL-12".into());
    state.tasks[0].branch =
        Some("roger/round-till-totals-once-at-the-end-of-the-sale-and-keep-refunds-consistent-57ce97".into());
    state.linear_issues = vec![LinearAssignedIssue {
        id: "lin-12".into(),
        identifier: "TILL-12".into(),
        title: "Totals drift by a penny".into(),
        url: "https://linear.app/orchard/issue/TILL-12".into(),
        ..Default::default()
    }];
    let title = "Round till totals once at the end of the sale and keep refunds consistent with the original receipt";
    state.decisions[0].title = title.into();
    state.decisions[0].questions[0].section_heading = Some("Design".into());
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some(
            "## Overview\n\nTotals drift by a penny, as the ticket says.\n\n\
             ## Design\n\nRounding moves into the sale.\n\n\
             ### Data Contracts\n\n```sql\nALTER TABLE sales ADD COLUMN rounded_total INTEGER NOT NULL;\n```\n\n\
             ### Flow\n\nThe basket asks the sale for its total.\n\n\
             #### Event schema\n\n`sale.closed` carries the rounded total.\n\n\
             ## Implementation\n\nShip it in two slices.\n\n\
             ## Verification\n\nReplay last month's receipts.\n\n\
             ## Risks\n\n- Old receipts cannot be rounded again once the column is filled.\n"
                .into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

#[test]
fn a_plan_card_leads_with_contracts_decisions_and_risks() {
    let mut app = harness(gift_wrap_plan());
    app.set_viewport(Size::new(1440.0, 900.0));
    shots(&mut app, "plan-declutter");
    let tree = app.dump_tree().unwrap();
    for shown in ["rounded_total", "carries the rounded total", "Where should rounding live?", "Old receipts cannot"] {
        assert!(tree.contains(shown), "{shown} missing from {tree}");
    }
    for hidden in ["as the ticket says", "The basket asks the sale", "two slices", "last month", "per line"] {
        assert!(!tree.contains(hidden), "{hidden} shown in {tree}");
    }
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-section-0", "label_contains": "Design", "selected": false },
            { "op": "assert_node", "test_id": "plan-section-1", "label_contains": "Implementation" },
            { "op": "assert_node", "test_id": "plan-section-2", "label_contains": "Verification" },
            { "op": "assert_absent", "test_id": "plan-section-3" },
            { "op": "click", "test_id": "plan-section-0" }
        ]),
    );
    shots(&mut app, "plan-declutter-design");
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("The basket asks the sale"), "{tree}");
    assert!(!tree.contains("two slices"), "{tree}");
    assert_eq!(tree.matches("carries the rounded total").count(), 1, "{tree}");

    run(&mut app, json!([{ "op": "click", "test_id": "plan-all-sections" }]));
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("two slices") && tree.contains("last month"), "{tree}");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-all-sections" },
            { "op": "click", "test_id": "plan-open-decision-1" }
        ]),
    );
    assert_eq!(app.state().plan_step, 2);
}

#[test]
fn a_plan_card_overview_toggles_from_the_action_bar() {
    let mut app = harness(gift_wrap_plan());
    app.set_viewport(Size::new(1440.0, 900.0));
    run(&mut app, json!([{ "op": "assert_node", "test_id": "plan-overview", "selected": false }]));
    shots(&mut app, "plan-overview-collapsed");
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("as the ticket says"), "{tree}");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-overview" },
            { "op": "assert_node", "test_id": "plan-overview", "selected": true }
        ]),
    );
    shots(&mut app, "plan-overview-expanded");
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("as the ticket says"), "{tree}");
    assert!(tree.contains("rounded_total"), "{tree}");

    run(&mut app, json!([{ "op": "click", "test_id": "plan-overview" }]));
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("as the ticket says"), "{tree}");
}

#[test]
fn a_plan_head_keeps_its_whole_title_and_copies_the_branch() {
    for (width, height) in [(1440.0, 900.0), (1100.0, 820.0), (390.0, 844.0)] {
        let mut app = harness(gift_wrap_plan());
        app.set_viewport(Size::new(width, height));
        if width < 500.0 {
            run(&mut app, json!([{ "op": "click", "test_id": "compact-tab-cards" }]));
        }
        let title = painted_text(&mut app, "Round till totals once").unwrap();
        let head = bounds(&mut app, "card-head");
        let branch = bounds(&mut app, "card-branch-copy");
        let auto = bounds(&mut app, "card-autonomy-toggle");
        assert!(title.height > 40.0, "{width}: {title:?}");
        assert!(title.y + title.height <= branch.y, "{width}: {title:?} {branch:?}");
        assert!(branch.width <= 221.0, "{width}: {branch:?}");
        assert!(branch.y + branch.height <= head.y + head.height);
        if width > 500.0 {
            assert!(auto.y < title.y + title.height && auto.x >= title.x + title.width);
        }
        run(&mut app, json!([{ "op": "click", "test_id": "card-branch-copy" }]));
        let branch = app.state().tasks[0].branch.clone().unwrap();
        assert!(app.take_effects().into_iter().any(|effect| matches!(
            effect,
            BackendEffect::Native(roger_core::NativeAction::CopyText(text)) if text == branch
        )));
        run(
            &mut app,
            json!([{ "op": "assert_node", "test_id": "card-branch-copy", "label_contains": "Copied" }]),
        );
        shots(&mut app, &format!("plan-head-{width}"));
    }
}

#[test]
fn a_revised_plan_still_shows_contracts_that_did_not_change() {
    let mut state = gift_wrap_plan();
    let mut old = state.artifacts[0].clone();
    old.id = "spec_old".into();
    old.decision_id = Some("odec_2".into());
    old.created_at = "2026-01-01T00:00:00Z".into();
    old.content = old.content.map(|text| text.replace("two slices", "one slice"));
    state.artifacts[0].created_at = "2026-02-01T00:00:00Z".into();
    state.artifacts.push(old);
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 900.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "plan-section-0", "label_contains": "• Implementation" },
            { "op": "assert_absent", "test_id": "plan-section-1" }
        ]),
    );
    shots(&mut app, "plan-revised");
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("rounded_total") && tree.contains("Old receipts cannot"), "{tree}");
    run(&mut app, json!([{ "op": "click", "test_id": "plan-compare" }]));
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("one slice") && tree.contains("two slices"), "{tree}");
}

#[test]
fn every_kind_of_thread_card_can_change_its_machine_from_the_header() {
    for (status, name) in [
        (OrchTaskStatus::Failed, "failed"),
        (OrchTaskStatus::Running, "building"),
        (OrchTaskStatus::Queued, "queued"),
        (OrchTaskStatus::Completed, "review"),
        (OrchTaskStatus::NeedsApproval, "permission"),
    ] {
        let mut state = live();
        state.workers = vec![roger_protocol::WorkerNodeView {
            id: "worker_attic".into(),
            name: "attic".into(),
            enabled: true,
            status: roger_protocol::WorkerNodeStatus::Online,
            ..Default::default()
        }];
        state.tasks = vec![OrchTask {
            id: "otask_7".into(),
            ticket_number: 7,
            title: "Fix how the till rounds split bills".into(),
            status,
            project_id: Some("p1".into()),
            branch: Some("roger/till-rounding-for-split-bills".into()),
            requested_node_id: Some("worker_attic".into()),
            model: "claude-opus-4-5".into(),
            ..Default::default()
        }];
        if status == OrchTaskStatus::NeedsApproval {
            permission(&mut state, "otask_7");
        }
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        if status != OrchTaskStatus::NeedsApproval {
            state.apply_action(UiAction::OpenThreadCard("otask_7".into()));
        }
        let mut app = harness(state);
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "card-title" },
                { "op": "assert_node", "test_id": "card-node-chip", "label_contains": "attic" }
            ]),
        );
        shots(&mut app, &format!("header-{name}"));
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "card-node-chip" },
                { "op": "click", "test_id": "card-node-opt-local" },
                { "op": "assert_node", "test_id": "card-node-chip", "label_contains": "This " }
            ]),
        );
    }
}

#[test]
fn plan_side_chat_renders_change_cards_inline_at_their_turn() {
    let mut state = live();
    three_question_plan(&mut state);
    state.artifacts = vec![OrchArtifact {
        id: "spec".into(),
        task_id: "otask_3".into(),
        decision_id: Some("odec_3".into()),
        kind: "spec".into(),
        content: Some("## Totals\n\nSales and refunds.\n\n## Rollout\n\n7-day preview.".into()),
        ..Default::default()
    }];
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_inline".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Totals & rollout".into(),
        section_heading: Some("Totals".into()),
        status: "open".into(),
        applied_live: true,
        messages: vec![
            OrchDecisionChatMessage {
                id: "u1".into(),
                role: "user".into(),
                content: "Include refunds in the totals rule.".into(),
                created_at: "2027-01-01T10:00:00Z".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "a1".into(),
                role: "assistant".into(),
                content: "Updated Totals to cover refunds.".into(),
                created_at: "2027-01-01T10:00:10Z".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "u2".into(),
                role: "user".into(),
                content: "Shorten the rollout preview.".into(),
                created_at: "2027-01-01T10:01:00Z".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "a2".into(),
                role: "assistant".into(),
                content: "Shortened the preview window to 7 days.".into(),
                created_at: "2027-01-01T10:01:10Z".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "u3".into(),
                role: "user".into(),
                content: "Any risks left?".into(),
                created_at: "2027-01-01T10:02:00Z".into(),
                ..Default::default()
            },
            OrchDecisionChatMessage {
                id: "a3".into(),
                role: "assistant".into(),
                content: "None beyond normal rollout monitoring.".into(),
                created_at: "2027-01-01T10:02:10Z".into(),
                ..Default::default()
            },
        ],
        edits: vec![
            OrchPlanSideChatEdit {
                id: "ed_1".into(),
                summary: "Include refunds in Totals".into(),
                spec_edits: vec![OrchPlanEdit {
                    section_heading: Some("Totals".into()),
                    before: "Sales only.".into(),
                    after: "Sales and refunds.".into(),
                }],
                message_id: Some("a1".into()),
                created_at: "2027-01-01T10:00:05Z".into(),
                ..Default::default()
            },
            OrchPlanSideChatEdit {
                id: "ed_2".into(),
                summary: "Shorten preview to 7 days".into(),
                spec_edits: vec![OrchPlanEdit {
                    section_heading: Some("Rollout".into()),
                    before: "30-day preview.".into(),
                    after: "7-day preview.".into(),
                }],
                message_id: None,
                created_at: "2027-01-01T10:01:05Z".into(),
                ..Default::default()
            },
            OrchPlanSideChatEdit {
                id: "ed_legacy".into(),
                summary: "Legacy unanchored tweak".into(),
                spec_edits: vec![OrchPlanEdit {
                    section_heading: Some("Totals".into()),
                    before: "Old".into(),
                    after: "New".into(),
                }],
                message_id: None,
                created_at: String::new(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 1100.0));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-pill-side_inline" },
            { "op": "assert_node", "test_id": "plan-split-side" },
            { "op": "assert_node", "test_id": "plan-side-edit-ed_1" },
            { "op": "assert_node", "test_id": "plan-side-undo-ed_1" },
            { "op": "assert_node", "test_id": "plan-side-edit-jump-ed_1" },
            { "op": "assert_node", "test_id": "plan-side-edit-ed_2" },
            { "op": "assert_node", "test_id": "plan-side-edit-ed_legacy" }
        ]),
    );
    shots(&mut app, "plan-side-chat-inline-edits");

    let a1 = bounds(&mut app, "plan-side:side_inline-msg-a1");
    let ed1 = bounds(&mut app, "plan-side-edit-ed_1");
    let u2 = bounds(&mut app, "plan-side:side_inline-msg-u2");
    let a2 = bounds(&mut app, "plan-side:side_inline-msg-a2");
    let ed2 = bounds(&mut app, "plan-side-edit-ed_2");
    let u3 = bounds(&mut app, "plan-side:side_inline-msg-u3");
    let a3 = bounds(&mut app, "plan-side:side_inline-msg-a3");
    let ed_legacy = bounds(&mut app, "plan-side-edit-ed_legacy");

    assert!(ed1.y >= a1.y && ed1.y + ed1.height <= u2.y, "ed1={ed1:?} a1={a1:?} u2={u2:?}");
    assert!(ed2.y >= a2.y && ed2.y + ed2.height <= u3.y, "ed2={ed2:?} a2={a2:?} u3={u3:?}");
    assert!(ed_legacy.y >= a3.y + a3.height, "ed_legacy={ed_legacy:?} a3={a3:?}");
}

#[test]
fn plan_side_chat_shows_animated_typing_dots_below_user_message_while_working() {
    let mut state = live();
    three_question_plan(&mut state);
    state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
        id: "side_1".into(),
        decision_id: "odec_3".into(),
        task_id: "otask_3".into(),
        title: "Refunds".into(),
        status: "open".into(),
        working: true,
        messages: vec![OrchDecisionChatMessage {
            id: "u1".into(),
            role: "user".into(),
            content: "Can we simplify the retry policy?".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "plan-pill-side_1" },
            { "op": "assert_node", "test_id": "plan-side:side_1-msg-u1" },
            { "op": "assert_node", "test_id": "plan-side-working" },
            { "op": "assert_node", "test_id": "chat-typing-dots" }
        ]),
    );
    let frame = app.render_frame().unwrap();
    let user_msg = frame
        .ui_tree
        .find_by_test_id("plan-side:side_1-msg-u1")
        .unwrap();
    let working = frame.ui_tree.find_by_test_id("plan-side-working").unwrap();
    assert!(
        working.bounds.y >= user_msg.bounds.bottom() - 1.0,
        "typing indicator should appear below user message: working={:?} user={:?}",
        working.bounds,
        user_msg.bounds
    );
    let dots = frame.ui_tree.find_by_test_id("chat-typing-dots").unwrap();
    assert_eq!(dots.children.len(), 3, "expected 3 typing dots");

    app.state_mut().features.chats.plan_side_chats[0].working = false;
    let finished = app.render_frame().unwrap();
    assert!(finished.ui_tree.find_by_test_id("plan-side-working").is_none());
    assert!(finished.ui_tree.find_by_test_id("chat-typing-dots").is_none());
}

#[test]
fn safeguard_block_card_and_labels() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        id: "otask_sg".into(),
        ticket_number: 42,
        title: "Audit authentication flow".into(),
        status: OrchTaskStatus::NeedsDecision,
        project_id: Some("p1".into()),
        agent_id: "claude".into(),
        model: "opus-low".into(),
        routing_slot: Some(roger_protocol::RoutingSlot::Medium),
        safeguard_block: Some(roger_protocol::SafeguardBlockInfo {
            agent_id: "claude".into(),
            model: "opus-low".into(),
            reason: "Provider safety filter rejected this request.".into(),
            message_id: Some("omsg_1".into()),
            at: "2027-01-01T22:00:00Z".into(),
        }),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "odec_sg".into(),
        task_id: "otask_sg".into(),
        kind: "decision".into(),
        title: "Blocked by Claude's safeguards".into(),
        question: "Provider safety filter rejected this request.".into(),
        options: vec![
            OrchDecisionOption {
                id: roger_protocol::SAFEGUARD_SWITCH_OPTION_ID.into(),
                label: "Switch to Gemini · medium".into(),
                description: Some("Resends the blocked request there".into()),
                recommended: true,
                routing: Some(roger_protocol::RoutingPick {
                    preset: Some("Gemini".into()),
                    slot: Some(roger_protocol::RoutingSlot::Medium),
                }),
                ..Default::default()
            },
            OrchDecisionOption {
                id: roger_protocol::SAFEGUARD_REWRITE_OPTION_ID.into(),
                label: "Rewrite the request".into(),
                description: Some("Your text replaces the blocked message".into()),
                ..Default::default()
            },
            OrchDecisionOption {
                id: roger_protocol::SAFEGUARD_STOP_OPTION_ID.into(),
                label: "Stop this thread".into(),
                description: Some("Keeps the branch and its changes".into()),
                ..Default::default()
            },
        ],
        status: "pending".into(),
        ..Default::default()
    }];
    let mut inspector_state = state.clone();
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "decision-safeguard-badge", "label_contains": "Blocked by safeguards" },
            { "op": "assert_node", "test_id": "card-status", "label_contains": "Blocked by safeguards" }
        ]),
    );
    shots(&mut app, "safeguard-card");

    inspector_state.apply_action(UiAction::OpenInspector {
        task_id: "otask_sg".into(),
        tab: roger_core::InspectorTab::Diff,
    });
    let mut inspector_app = harness(inspector_state);
    run(
        &mut inspector_app,
        json!([
            { "op": "assert_node", "test_id": "inspector-safeguard-badge", "label_contains": "Blocked by safeguards" }
        ]),
    );
    shots(&mut inspector_app, "safeguard-inspector");
}
