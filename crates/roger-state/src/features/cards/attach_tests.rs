use crate::client::ApiError;
use crate::features::cards::approval::approval_reject_draft;
use crate::features::cards::{decision_draft_key, decision_question_draft_key};
use crate::fields::{files_target, plan_reply_field};
use crate::{AppState, BackendEffect, CanvasMode, ConnectionStatus, UiAction};
use roger_core::CardsAction;
use roger_protocol::*;

fn state() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:1", false);
    state.connection = ConnectionStatus::Connected;
    state.tasks = vec![OrchTask {
        id: "t-1".into(),
        status: OrchTaskStatus::NeedsDecision,
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "d-1".into(),
        kind: "plan".into(),
        task_id: "t-1".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn attach(state: &mut AppState, draft: &str) -> Attachment {
    state.apply_action(UiAction::DropFiles {
        target: files_target(draft),
        paths: vec!["/tmp/till.png".into()],
    });
    let key = state.features.composer.extras[draft].attachments[0]
        .key
        .clone();
    let file = Attachment {
        id: "file-1".into(),
        original_name: "till.png".into(),
        ..Default::default()
    };
    state.apply_upload(draft, &key, Ok(file.clone()));
    file
}

fn command(effect: Option<BackendEffect>) -> ApiCommand {
    match effect {
        Some(BackendEffect::Api(command)) => *command,
        other => panic!("nothing was sent: {other:?}"),
    }
}

#[test]
fn a_file_on_its_own_asks_for_a_new_plan() {
    let mut state = state();
    let file = attach(&mut state, &decision_draft_key("d-1"));
    let effect = state.apply_action(CardsAction::SubmitNote.into());
    let ApiCommand::Decision(DecisionCommand::Resolve { body, .. }) = command(effect) else {
        panic!("not a resolve");
    };
    assert_eq!(body.action.as_deref(), Some("revise"));
    assert_eq!(body.attachments, vec![file]);
}

#[test]
fn a_plan_reply_takes_its_files_and_keeps_them_while_queued() {
    let mut state = state();
    let mut reply = OrchPlanReply {
        id: "r-1".into(),
        decision_id: "d-1".into(),
        status: "open".into(),
        working: true,
        ..Default::default()
    };
    state.upsert_plan_reply(reply.clone());
    let draft = plan_reply_field("r-1");
    let file = attach(&mut state, &draft);
    state.apply_action(CardsAction::SendPlanReply("r-1".into()).into());
    assert!(!state.features.composer.extras.contains_key(&draft));

    reply.working = false;
    reply.updated_at = "2026-01-02".into();
    state.pending_effects.clear();
    state.upsert_plan_reply(reply);
    let sent = state.pending_effects.pop();
    let ApiCommand::Plan(PlanCommand::SendReplyMessage { body, .. }) = command(sent) else {
        panic!("not a reply");
    };
    assert_eq!(body.attachments, vec![file]);
}

#[test]
fn a_side_chat_message_takes_its_files() {
    let mut state = state();
    let target = StreamTarget::PlanSideChat {
        chat_id: "s-1".into(),
    };
    let file = attach(&mut state, &target.key());
    let effect = state.apply_action(
        CardsAction::SendSideChat {
            decision_id: "d-1".into(),
            chat_id: "s-1".into(),
        }
        .into(),
    );
    let Some(BackendEffect::Stream(command)) = effect else {
        panic!("nothing was streamed: {effect:?}");
    };
    let StreamCommand::PlanSideChat { body, .. } = *command else {
        panic!("not a side chat");
    };
    assert_eq!(body.attachments, vec![file]);
    assert!(!state.features.composer.extras.contains_key(&target.key()));
}

#[test]
fn a_rejection_waits_for_its_files_and_then_sends_them() {
    let mut state = state();
    state.apply_server_event(ServerEvent::ApprovalRequested(ApprovalRequestRecord {
        id: "a1".into(),
        status: "pending".into(),
        ..Default::default()
    }));
    let draft = approval_reject_draft("a1");
    state.apply_action(UiAction::DropFiles {
        target: files_target(&draft),
        paths: vec!["/tmp/till.png".into()],
    });
    let early = state.apply_action(CardsAction::RejectRequest("a1".into()).into());
    assert!(early.is_none(), "still uploading");

    state.features.composer.extras.remove(&draft);
    let file = attach(&mut state, &draft);
    let effect = state.apply_action(CardsAction::RejectRequest("a1".into()).into());
    let sent = command(effect);
    let ApiCommand::Chat(ChatCommand::RespondApproval { body, .. }) = &sent else {
        panic!("not an answer");
    };
    assert_eq!(body.attachments, vec![file]);
    state.apply_failure(&sent, &ApiError::local("offline"));
    assert!(state.features.composer.extras.contains_key(&draft));
}

#[test]
fn per_question_plan_attachments_queue_notes_validate_custom_and_merge_on_resolve() {
    let mut state = state();
    state.decisions[0].questions = vec![OrchDecisionQuestion {
        id: "q1".into(),
        prompt: "Rate?".into(),
        section_heading: Some("Steps".into()),
        options: vec![OrchDecisionOption {
            id: "o1".into(),
            label: "50p".into(),
            description: None,
            recommended: true,
            terminal_command: None,
            routing: None,
        }],
        allow_custom: true,
    }];

    let q_draft = decision_question_draft_key("d-1", "q1");
    state.apply_action(UiAction::DropFiles {
        target: files_target(&q_draft),
        paths: vec!["/tmp/spec.png".into()],
    });
    let key = state.features.composer.extras[&q_draft].attachments[0]
        .key
        .clone();
    assert!(
        state
            .apply_action(UiAction::ApproveDecision {
                decision_id: "d-1".into(),
            })
            .is_none(),
        "uploading question file blocks resolve"
    );

    let file = Attachment {
        id: "qfile-1".into(),
        filename: "abc_spec.png".into(),
        original_name: "spec.png".into(),
        ..Default::default()
    };
    state.apply_upload(&q_draft, &key, Ok(file.clone()));
    assert_eq!(state.queued_section_notes_count(&state.decisions[0]), 1);

    state.apply_action(
        CardsAction::PickOption {
            decision_id: "d-1".into(),
            question_id: "q1".into(),
            option_id: None,
        }
        .into(),
    );
    assert_eq!(state.unanswered_question("d-1"), None);

    let effect = state.apply_action(UiAction::ApproveDecision {
        decision_id: "d-1".into(),
    });
    let ApiCommand::Decision(DecisionCommand::Resolve { body, .. }) = command(effect) else {
        panic!("not a resolve");
    };
    assert_eq!(body.attachments, vec![file]);
    let answer = body.answer.as_deref().unwrap_or("");
    assert!(answer.contains("See attached files"), "answer={answer}");
    assert!(answer.contains("Files: spec.png (abc_spec.png)"), "answer={answer}");
}
