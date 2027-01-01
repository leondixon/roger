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
            measurer: None,
            precomputed_dock: None,
            cached_deck_cards: std::cell::OnceCell::new(),
        };
        let list = transcript(
            &ctx,
            Transcript {
                id: "chat:one".into(),
                kind,
                task_id: None,
                chat_id: None,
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
                live_below: None,
                trailing: None,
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
    assert_eq!(working.label, "Reading lib.rs…");

    let web_search = render(
        Kind::Chat,
        &[],
        Some(json!({
            "tool_calls": [{
                "id": "t-web",
                "kind": "search",
                "title": "\"site:huggingface.co/datasets/daftAI2026/lowpoly-world-assets villager OR peasant OR character OR hu"
            }],
        })),
    );
    assert_eq!(
        web_search.ui_tree.find_by_test_id("chat-working").unwrap().label,
        "Searching the web…"
    );

    let shell_cmd = render(
        Kind::Chat,
        &[],
        Some(json!({
            "tool_calls": [{
                "id": "t-cmd",
                "kind": "execute",
                "title": "cargo nextest run --workspace"
            }],
        })),
    );
    assert_eq!(
        shell_cmd.ui_tree.find_by_test_id("chat-working").unwrap().label,
        "Running tests…"
    );

    let with_summary = render(
        Kind::Chat,
        &[],
        Some(json!({
            "tool_calls": [{
                "id": "t-sum",
                "kind": "execute",
                "title": "run_command",
                "input": { "CommandLine": "cargo test", "toolSummary": "Unit test execution" }
            }],
        })),
    );
    assert_eq!(
        with_summary.ui_tree.find_by_test_id("chat-working").unwrap().label,
        "Unit test execution"
    );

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

#[test]
fn working_and_streaming_text_wrap_within_the_transcript_width() {
    let long_tool = "Read /Users/leon/Library/ApplicationSupport/Clankers/very/deep/nested/path/with/an_unbroken_filename.rs";
    let summarized = render(
        Kind::Chat,
        &[],
        Some(json!({"tool_calls": [{"id": "t1", "title": long_tool}]})),
    );
    assert_eq!(
        summarized.ui_tree.find_by_test_id("chat-working").unwrap().label,
        "Reading an_unbroken_filename.rs…"
    );

    let long_thought = "Checking_very_deep_nested_reasoning_step_with_an_unbroken_identifier_that_must_wrap_cleanly_inside_row";
    let expected_tool: String = long_thought.chars().take(100).collect();
    let long_token = "a".repeat(140);
    let live = json!({
        "text": long_token,
        "thoughts": [long_thought],
    });
    let frame = render(Kind::Chat, &[], Some(live));
    let working = frame.ui_tree.find_by_test_id("chat-working").unwrap();
    let text_cmd = frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::Text {
                bounds,
                text,
                style,
            } if text == &expected_tool => Some((bounds, style)),
            _ => None,
        })
        .expect("working status paint command");
    assert!(text_cmd.1.wrap, "working status must wrap");
    assert!(
        text_cmd.0.right() <= working.bounds.right() + 0.5,
        "working status overflows row: {:?} vs {:?}",
        text_cmd.0,
        working.bounds
    );
    assert!(
        text_cmd.0.height > text_cmd.1.size * text_cmd.1.line_height * 1.5,
        "expected wrapped working status height, got {:?}",
        text_cmd.0
    );

    let live_row = frame.ui_tree.find_by_test_id("chat:one-live").unwrap();
    let rich_bounds = frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::RichText { bounds, text, .. }
                if text.plain_text().contains("aaaa") =>
            {
                Some(bounds)
            }
            _ => None,
        })
        .expect("streaming rich text paint command");
    assert!(
        rich_bounds.right() <= live_row.bounds.right() + 0.5,
        "streaming text overflows row: {:?} vs {:?}",
        rich_bounds,
        live_row.bounds
    );
    assert!(
        rich_bounds.height > 30.0,
        "expected wrapped streaming text height, got {:?}",
        rich_bounds
    );

    let interrupted_frame = render(
        Kind::Chat,
        &[],
        Some(json!({"text": "Partial", "interrupted": true})),
    );
    let interrupted_cmd = interrupted_frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::Text { text, style, .. }
                if text == "Interrupted. This reply was not finished." =>
            {
                Some(style)
            }
            _ => None,
        })
        .expect("interrupted paint command");
    assert!(interrupted_cmd.wrap, "interrupted notice must wrap");
}

#[test]
fn typing_dots_animate_while_replying_and_hide_when_done_errored_or_stopped() {
    let entries = [said("m1", true, "Can you summarize this?")];

    let mut waiting = render(Kind::Chat, &entries, Some(json!({})));
    assert!(waiting.ui_tree.find_by_test_id("chat-working").is_some());
    assert!(waiting.ui_tree.find_by_test_id("chat-typing-dots").is_some());
    let bounces: Vec<(usize, roger_core::Bounce, f32)> = waiting
        .interaction
        .live
        .iter()
        .filter_map(|live| match (&live.motion, &live.resting) {
            (roger_core::LiveMotion::Bounce(bounce), roger_core::PaintCommand::Rect { bounds, .. }) => {
                Some((live.command, *bounce, bounds.y))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        bounces.len(),
        3,
        "expected 3 bouncing typing dots: {bounces:?}"
    );
    assert!(bounces[0].1.phase < bounces[1].1.phase);
    assert!(bounces[1].1.phase < bounces[2].1.phase);

    waiting.repaint_live(0.33);
    let dot_state = |frame: &FrameOutput, idx: usize| match &frame.paint_list.commands[bounces[idx].0] {
        roger_core::PaintCommand::Rect { bounds, fill, .. } => (bounds.y, fill.a),
        other => panic!("expected rect command for dot {idx}, got {other:?}"),
    };
    let (y0_peak, a0_peak) = dot_state(&waiting, 0);
    let (y1_rise, a1_rise) = dot_state(&waiting, 1);
    let (y2_rest, a2_rest) = dot_state(&waiting, 2);
    assert!(
        y0_peak < bounces[0].2 - 3.0,
        "first dot should lift at its peak: y={y0_peak}, rest={}",
        bounces[0].2
    );
    assert!(
        y1_rise < bounces[1].2 && y1_rise > y0_peak,
        "second dot should lag behind first dot: y1={y1_rise}, y0={y0_peak}, rest={}",
        bounces[1].2
    );
    assert!(
        (y2_rest - bounces[2].2).abs() < 0.01,
        "third dot should rest on baseline before its hop: y2={y2_rest}, rest={}",
        bounces[2].2
    );
    assert!(a0_peak > a1_rise && a1_rise > a2_rest);

    waiting.repaint_live(0.714);
    let (y0_landed, _) = dot_state(&waiting, 0);
    let (y2_peak, _) = dot_state(&waiting, 2);
    assert!((y0_landed - bounces[0].2).abs() < 0.01);
    assert!(y2_peak < bounces[2].2 - 3.0);

    let streaming = render(Kind::Chat, &entries, Some(json!({"text": "Sure, here is"})));
    assert!(streaming.ui_tree.find_by_test_id("chat-working").is_some());
    assert!(streaming.ui_tree.find_by_test_id("chat-typing-dots").is_some());

    let done = render(
        Kind::Chat,
        &[said("m1", true, "Can you summarize this?"), said("m2", false, "All done.")],
        None,
    );
    assert!(done.ui_tree.find_by_test_id("chat-working").is_none());
    assert!(done.ui_tree.find_by_test_id("chat-typing-dots").is_none());

    let errored = render_full(Kind::Chat, &entries, &[], &[], None, Some("Network failed"));
    assert!(errored.ui_tree.find_by_test_id("chat-working").is_none());
    assert!(errored.ui_tree.find_by_test_id("chat-typing-dots").is_none());

    let stopped = render(
        Kind::Chat,
        &entries,
        Some(json!({"text": "Partial", "interrupted": true})),
    );
    assert!(stopped.ui_tree.find_by_test_id("chat-working").is_none());
    assert!(stopped.ui_tree.find_by_test_id("chat-typing-dots").is_none());
}
