use super::*;
use crate::resolve_embedded_tokens;
use roger_core::{AccentName, FrameOutput, ThemeMode, UiAction};
use roger_kit::Interaction;
use roger_layout::compute_frame;
use roger_state::AppState;
use roger_text::FontEngine;
use serde_json::json;
use std::convert::Infallible;

const WINDOW: Size = Size::new(420.0, 500.0);

fn render(kind: Kind, entries: &[(&str, bool, String)], live: Option<serde_json::Value>) -> FrameOutput {
    render_full(kind, entries, &[], &[], live, None)
}

fn render_full(
    kind: Kind,
    entries: &[(&str, bool, String)],
    attachments: &[Attachment],
    tool_calls: &[ToolCallRecord],
    live: Option<serde_json::Value>,
    error: Option<&str>,
) -> FrameOutput {
    let state = AppState::default();
    let tokens = resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
    let live: Option<LiveReply> = live.map(|v| serde_json::from_value(v).expect("a live reply"));
    let fonts = FontEngine::new();
    let mut ui = Interaction::default();
    ui.settle(&tokens, |ui| {
        let ctx = RenderCtx {
            state: &state,
            tokens: &tokens,
            viewport: WINDOW,
            time_sec: 0.0,
            ui,
            focused_test_id: None,
            hovered_test_id: None,
            hot_reload_generation: 0,
            precomputed_dock: None,
            cached_deck_cards: std::cell::OnceCell::new(),
        };
        let list = transcript(
            &ctx,
            Transcript {
                id: "chat:one".into(),
                kind,
                entries: entries
                    .iter()
                    .enumerate()
                    .map(|(at, (id, user, content))| Entry {
                        id,
                        user: *user,
                        content,
                        attachments: if at == 0 { attachments } else { &[] },
                        tool_calls: if *user { &[] } else { tool_calls },
                    })
                    .collect(),
                live: live.as_ref(),
                error,
                retry: None,
                empty: Element::text("Nothing yet", TextStyle::default()).with_test_id("empty"),
                below: None,
            },
        );
        let root = Element::column(Role::Window)
            .with_style(LayoutStyle::column().w_full().h_full())
            .child(list);
        Ok::<_, Infallible>(compute_frame(&root, WINDOW, &fonts))
    })
    .unwrap()
}

fn labels(frame: &FrameOutput) -> String {
    frame.ui_tree.format_indented()
}

fn action_of<'a>(frame: &'a FrameOutput, test_id: &str) -> &'a UiAction {
    frame
        .action_for_test_id(test_id)
        .unwrap_or_else(|| panic!("no action on {test_id} in\n{}", labels(frame)))
}

fn said(id: &str, user: bool, content: &str) -> (&'static str, bool, String) {
    let id = Box::leak(id.to_string().into_boxed_str());
    (id, user, content.to_string())
}

#[test]
fn shows_the_empty_state_only_while_there_is_nothing() {
    assert!(render(Kind::Chat, &[], None)
        .ui_tree
        .find_by_test_id("empty")
        .is_some());
    let frame = render(Kind::Chat, &[said("m1", true, "hello")], None);
    assert!(frame.ui_tree.find_by_test_id("empty").is_none());
    assert!(labels(&frame).contains("Your message"));
}

#[test]
fn attachments_preview_images_and_save_files() {
    let file = |id: &str, name: &str, is_image| Attachment {
        id: id.into(),
        original_name: name.into(),
        url: format!("/uploads/{id}"),
        size: 2048,
        is_image,
        ..Default::default()
    };
    let attached = [file("a1", "shot.png", true), file("a2", "notes.txt", false)];
    let frame = render_full(
        Kind::Chat,
        &[said("m1", true, "look")],
        &attached,
        &[],
        None,
        None,
    );
    let tree = labels(&frame);
    assert!(tree.contains("Preview shot.png"), "{tree}");
    assert!(tree.contains("Save notes.txt (2.0 KB)"), "{tree}");
    assert_eq!(
        *action_of(&frame, "attachment-a1"),
        ShellAction::OpenLightbox {
            images: vec![attached[0].clone()],
            index: 0
        }
        .into()
    );
    assert_eq!(
        *action_of(&frame, "attachment-a2"),
        UiAction::Native(NativeAction::SaveAttachment {
            url: "/uploads/a2".into(),
            filename: Some("notes.txt".into()),
        })
    );
}

#[test]
fn a_reply_being_written_shows_the_message_its_text_and_the_running_tool() {
    let live = json!({
        "prompt": "what changed?",
        "text": "Looking at **it**",
        "tool_calls": [{"id": "t1", "title": "Read src/lib.rs"}],
    });
    let frame = render(Kind::Chat, &[], Some(live));
    let tree = labels(&frame);
    for shown in ["Your message", "what changed?", "Streaming reply", "Looking at it"] {
        assert!(tree.contains(shown), "{shown}\n{tree}");
    }
    let working = frame.ui_tree.find_by_test_id("chat-working").unwrap();
    assert_eq!(working.label, "Read src/lib.rs");

    let waiting = render(Kind::Chat, &[], Some(json!({})));
    let working = waiting.ui_tree.find_by_test_id("chat-working").unwrap();
    assert_eq!(working.label, "Thinking…");
}

#[test]
fn a_decision_reply_counts_lookups_and_drops_the_status_once_text_arrives() {
    let live = json!({"text": "It depends", "tool_calls": [{"id": "t1", "title": "Read"}]});
    let frame = render(Kind::Decision, &[], Some(live));
    assert!(labels(&frame).contains("Checked 1 repo lookup"));
    assert!(frame.ui_tree.find_by_test_id("chat-working").is_none());

    let calls = [ToolCallRecord::default(), ToolCallRecord::default()];
    let entries = [said("m1", false, "Done")];
    let finished = render_full(Kind::Decision, &entries, &[], &calls, None, None);
    let tree = labels(&finished);
    assert!(tree.contains("Checked 2 repo lookups"), "{tree}");
    assert!(tree.contains("Assistant response"), "{tree}");
    let chat = render_full(Kind::Chat, &entries, &[], &calls, None, None);
    assert!(!labels(&chat).contains("repo lookup"));
}

#[test]
fn an_error_is_an_alert_under_the_messages_even_when_there_are_none() {
    for entries in [vec![], vec![said("m1", true, "hi")]] {
        let frame = render_full(Kind::Chat, &entries, &[], &[], None, Some("Agent exited"));
        let alert = frame.ui_tree.find_by_test_id("chat-error").unwrap();
        assert_eq!((alert.role, alert.label.as_str()), (Role::Alert, "Agent exited"));
    }
}

#[test]
fn a_long_chat_lays_out_only_the_end_of_it() {
    let entries: Vec<_> = (0..600)
        .map(|i| said(&format!("m{i}"), i % 2 == 0, &format!("message number {i}")))
        .collect();
    let frame = render(Kind::Chat, &entries, None);
    let tree = labels(&frame);
    assert!(tree.contains("message number 599"), "{tree}");
    assert!(!tree.contains("message number 100"));
    let rows = frame.ui_tree.find_by_test_id("chat:one").unwrap();
    assert!(rows.children.len() < 60, "{}", rows.children.len());
    let region = &frame.interaction.text_regions[frame.interaction.text_regions.len() - 1];
    assert_eq!(region.id, "chat:one");
}

#[test]
fn a_cut_off_reply_is_marked_and_no_longer_looks_busy() {
    let entries = [("m1", true, "why?".to_string())];
    let live = json!({"text": "Because the", "interrupted": true});
    let frame = render(Kind::Chat, &entries, Some(live));
    let tree = labels(&frame);
    assert!(frame.ui_tree.find_by_test_id("chat-interrupted").is_some(), "{tree}");
    assert!(frame.ui_tree.find_by_test_id("chat:one-live").is_some(), "{tree}");
    assert!(frame.ui_tree.find_by_test_id("chat-working").is_none(), "{tree}");
}
