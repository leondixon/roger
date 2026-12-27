use super::super::standalone::tests::{live, target};
use crate::features::shell::KeyContext;
use crate::fields::chat_field;
use crate::logic::integrations::shortcuts::KeyPress;
use crate::{AppState, BackendEffect};
use roger_core::{CanvasMode, ChatsAction, UiAction, UiCommand};
use roger_protocol::{ApiCommand, OrchDecision, PlanCommand};

fn quote(state: &mut AppState, field: &str, text: &str, at: Option<(usize, usize)>) {
    let action = ChatsAction::Quote {
        field: field.to_string(),
        text: text.to_string(),
        at,
        region: None,
    };
    assert!(state.apply_action(action.into()).is_none());
}

fn pending_plan() -> OrchDecision {
    OrchDecision {
        id: "d1".to_string(),
        task_id: "t1".to_string(),
        kind: "plan".to_string(),
        status: "pending".to_string(),
        ..OrchDecision::default()
    }
}

fn commands(state: &mut AppState) -> Vec<UiCommand> {
    state
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Ui(command) => Some(command),
            _ => None,
        })
        .collect()
}

#[test]
fn a_quote_lands_in_the_field_named_and_takes_focus() {
    let mut state = live();
    quote(&mut state, "launcher-input", "the last row", None);
    assert!(state.composer_text.contains("the last row"));
    assert_eq!(
        commands(&mut state),
        [
            UiCommand::Focus {
                id: "launcher-input".to_string()
            },
            UiCommand::ClearSelection
        ]
    );

    let field = chat_field(&target("a"));
    quote(&mut state, &field, "a passage", None);
    assert!(state.features.chats.drafts[&target("a").key()].contains("a passage"));
}

#[test]
fn a_quote_into_a_card_note_fills_the_note_of_the_card_on_screen() {
    let mut state = live();
    state.decisions = vec![pending_plan()];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.take_effects();
    quote(&mut state, "plan-note-input", "step two", None);
    assert!(state.card_note_text.contains("step two"));
}

#[test]
fn submitting_a_decision_note_uses_the_draft_field_text() {
    let mut state = live();
    state.decisions = vec![pending_plan()];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.take_effects();
    quote(&mut state, "note:d1", "step two", None);
    state.apply_action(UiAction::InputChanged {
        id: "note:d1".to_string(),
        text: "“step two” please keep it short".to_string(),
    });
    assert!(state.card_note_text.is_empty());
    let effect = state.apply_action(roger_core::CardsAction::SubmitNote.into());
    assert!(matches!(effect, Some(BackendEffect::Api(_))));
}

#[test]
fn a_quote_goes_in_at_the_caret_of_a_field_on_screen() {
    let mut state = live();
    state.composer_text = "before after".to_string();
    quote(&mut state, "launcher-input", "quoted", Some((7, 7)));
    let Some(UiCommand::InsertText { id, text, range }) = commands(&mut state).into_iter().next()
    else {
        panic!("expected an insert");
    };
    assert_eq!((id.as_str(), range), ("launcher-input", Some((7, 7))));
    assert!(text.contains("quoted"));
}

#[test]
fn a_blank_passage_changes_nothing() {
    let mut state = live();
    quote(&mut state, "launcher-input", "  \n ", None);
    assert!(state.composer_text.is_empty());
    assert!(commands(&mut state).is_empty());
}

#[test]
fn quoting_to_the_launcher_leaves_the_full_screen_viewer() {
    let mut state = live();
    state.inspector_task_id = Some("task-1".to_string());
    quote(&mut state, "launcher-input", "from the viewer", None);
    assert!(state.inspector_task_id.is_none());
    assert!(state.composer_text.contains("from the viewer"));
}

#[test]
fn a_side_chat_on_a_passage_is_opened_on_the_pending_plan() {
    let mut state = live();
    state.decisions = vec![pending_plan()];
    let pick = |state: &mut AppState, decision: &str| {
        let action = ChatsAction::SideChatOnPassage {
            decision_id: decision.to_string(),
            text: "  a tick box  ".to_string(),
        };
        state.apply_action(action.into())
    };
    let Some(BackendEffect::Api(command)) = pick(&mut state, "d1") else {
        panic!("expected a command");
    };
    let ApiCommand::Plan(PlanCommand::CreateSideChat { decision_id, body }) = *command else {
        panic!("expected a side chat, got {command:?}");
    };
    assert_eq!(decision_id, "d1");
    assert_eq!(body.highlight_text, "a tick box");
    assert_eq!(body.title.as_deref(), Some("a tick box"));

    state.decisions[0].status = "resolved".to_string();
    assert!(pick(&mut state, "d1").is_none());
    assert!(pick(&mut state, "unknown").is_none());
}

#[test]
fn the_toolbar_answers_to_its_keys_only_while_it_is_up() {
    let mut state = live();
    let quoting = UiAction::DismissDeckCard("a".to_string());
    let context = KeyContext {
        passage: vec![("KeyQ", quoting.clone())],
        ..KeyContext::default()
    };
    let press = |code, meta, alt, shift| KeyPress {
        code,
        key: "",
        meta,
        ctrl: false,
        alt,
        shift,
    };
    let quote = press("KeyQ", true, false, true);
    assert_eq!(
        state.key_action(&quote, context.clone()),
        Some(quoting.clone())
    );
    assert_ne!(
        state.key_action(&quote, KeyContext::default()),
        Some(quoting)
    );
    let down = press("ArrowDown", false, true, false);
    assert!(matches!(
        state.key_action(&down, context),
        Some(UiAction::Ui(UiCommand::Focus { id })) if id == "selection-quote"
    ));
    state.take_effects();
}

#[test]
fn jumping_to_a_plan_quote_switches_section_highlights_and_scrolls() {
    let mut state = live();
    let mut decision = pending_plan();
    decision.title = "Checkout Plan".into();
    state.decisions = vec![decision];
    state.artifacts = vec![roger_protocol::OrchArtifact {
        id: "art_plan".into(),
        task_id: "t1".into(),
        decision_id: Some("d1".into()),
        kind: "spec".into(),
        content: Some(
            "## Overview\n\nIntro details.\n\n## Refunds\n\nRound at the end of the sale.\n".into(),
        ),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.take_effects();

    let quote_action = ChatsAction::Quote {
        field: "note:d1".into(),
        text: "Round at the end of the sale.".into(),
        at: None,
        region: Some("card-passage:decision:d1".into()),
    };
    assert!(state.apply_action(quote_action.into()).is_none());
    state.take_effects();

    let jump = ChatsAction::JumpToQuote {
        quote: "“Round at the end of the sale.”".into(),
        region: None,
        decision_id: Some("d1".into()),
        artifact_id: None,
        heading: None,
    };
    let effect = state.apply_action(jump.into());
    assert!(matches!(
        effect,
        Some(BackendEffect::Ui(UiCommand::ScrollToText { ref region, ref texts }))
            if region == "card-passage:decision:d1"
                && texts.iter().any(|t| t.contains("Round at the end of the sale"))
    ));
    let view = state
        .features
        .cards
        .plan_view
        .as_ref()
        .expect("plan view loaded");
    let open = state.plan_open_section("d1", view).expect("open section");
    let refunds_id = view
        .sections
        .iter()
        .find(|s| s.heading == "Refunds")
        .expect("refunds section")
        .id
        .clone();
    assert_eq!(open, refunds_id);
    assert_eq!(
        state.features.chats.highlighted_quote.as_deref(),
        Some("Round at the end of the sale.")
    );
}

#[test]
fn jumping_to_an_artifact_quote_opens_read_mode_and_scrolls() {
    let mut state = live();
    let jump = ChatsAction::JumpToQuote {
        quote: "Larger refunds go back to the card.".into(),
        region: None,
        decision_id: None,
        artifact_id: Some("brief".into()),
        heading: Some("Refund policy".into()),
    };
    let effect = state.apply_action(jump.into());
    assert_eq!(
        effect,
        Some(BackendEffect::Ui(UiCommand::ScrollToText {
            region: "artifact-passage-brief".into(),
            texts: vec![
                "Larger refunds go back to the card.".into(),
                "Refund policy".into(),
            ],
        }))
    );
    assert_eq!(
        state.features.chats.highlighted_quote.as_deref(),
        Some("Larger refunds go back to the card.")
    );
}
