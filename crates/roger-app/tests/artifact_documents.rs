#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    ArtifactsAction, DocumentAction, InputEvent, InspectorTab, Modifiers, NativeAction, Point,
    PointerButton, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode, WebContent,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const BRIEF: &str = "# Returns desk\n\n## Opening hours\n\nThe desk opens at **09:00** and closes at 17:30.\n\n## Refunds\n\n- Cash refunds under 20 pounds are paid at once.\n- Larger refunds go back to the card.\n\n| Item | Window |\n|---|---|\n| Tools | 30 days |\n| Plants | 7 days |\n";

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

fn artifact(kind: &str, content: &str) -> OrchArtifact {
    OrchArtifact {
        id: "brief".into(),
        task_id: "t1".into(),
        kind: kind.into(),
        title: "Returns desk brief".into(),
        content: Some(content.into()),
        version: 3,
        created_at: "2026-12-20T09:00:00Z".into(),
        ..Default::default()
    }
}

fn live(artifact: OrchArtifact) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.now_ms = 1_766_480_400_000;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![serde_json::from_value(json!({
        "id": "t1", "title": "Write the returns brief", "project_id": "p1"
    }))
    .unwrap()];
    state.artifacts = vec![artifact];
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Artifacts,
    });
    state.take_effects();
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

#[test]
fn a_document_reads_as_markdown() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    shots(&mut app, "read");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-editor", "label_contains": "Returns desk brief" }]),
    );
}

#[test]
fn a_document_that_cannot_be_loaded_says_so() {
    let mut missing = artifact("doc", "");
    missing.content = None;
    let mut app = harness(live(missing));
    shots(&mut app, "read-empty");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-no-content" }]),
    );
}

fn click(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> Option<UiAction> {
    app.click_test_id(test_id).unwrap()
}

fn document(action: DocumentAction) -> Option<UiAction> {
    Some(ArtifactsAction::Document(action).into())
}

#[test]
fn editing_marks_the_document_unsaved_and_saves_it() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    click(&mut app, "artifact-mode-source");
    shots(&mut app, "source");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-save", "label_contains": "Saved" },
            { "op": "click", "test_id": "artifact:brief" },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "# Returns desk\nClosed on Sundays." },
            { "op": "assert_node", "test_id": "artifact-save", "label_contains": "Save*" },
        ]),
    );
    click(&mut app, "artifact-mode-split");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-edit-state", "label_contains": "Unsaved" }]),
    );
    shots(&mut app, "split");
    assert_eq!(
        click(&mut app, "artifact-save"),
        Some(ArtifactsAction::Save("brief".into()).into())
    );
    assert_eq!(
        click(&mut app, "artifact-discard"),
        Some(ArtifactsAction::Discard("brief".into()).into())
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-edit-state", "label_contains": "v3" }]),
    );
}

#[test]
fn a_newer_version_asks_before_overwriting() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    app.state_mut()
        .apply_action(UiAction::from(ArtifactsAction::Edit {
            artifact_id: "brief".into(),
            text: "# Mine".into(),
        }));
    app.state_mut().artifacts[0].version = 4;
    shots(&mut app, "conflict-version");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-conflict" }]),
    );
    assert_eq!(
        click(&mut app, "artifact-overwrite"),
        document(DocumentAction::Overwrite("brief".into()))
    );
}

#[test]
fn a_file_changed_underneath_is_not_overwritten_silently() {
    let mut filed = artifact("doc", BRIEF);
    filed.path = Some("/work/desk/returns.md".into());
    let mut state = live(filed);
    state.apply_action(UiAction::from(ArtifactsAction::Edit {
        artifact_id: "brief".into(),
        text: "# Mine".into(),
    }));
    state.apply_action(UiAction::from(ArtifactsAction::Save("brief".into())));
    let read: ApiCommand = ReviewCommand::ReadFile {
        task_id: "t1".into(),
        path: "/work/desk/returns.md".into(),
    }
    .into();
    let file = TaskFileResponse {
        path: "/work/desk/returns.md".into(),
        display_path: "returns.md".into(),
        content: Some("# Edited in another editor".into()),
        truncated: false,
    };
    state.apply_response(
        &read,
        ApiResponse::Review(ReviewReply::ReadFile(Box::new(file))),
    );
    let mut app = harness(state);
    shots(&mut app, "conflict-file");
    assert_eq!(
        click(&mut app, "artifact-keep-editing"),
        document(DocumentAction::KeepEditing("brief".into()))
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-conflict" }]),
    );
}

#[test]
fn focus_reader_replaces_comments_rail_with_single_thread_card_and_history() {
    let mut open_chat = side_chat("open");
    open_chat.id = "c1".into();
    let mut second_chat = side_chat("open");
    second_chat.id = "c2".into();
    second_chat.title = "Refunds".into();
    second_chat.position = 1;
    second_chat.anchor = Some(OrchSideChatQuote {
        id: "q2".into(),
        kind: "text".into(),
        label: "Refunds".into(),
        text: Some("Larger refunds go back to the card.".into()),
        section_heading: Some("Refunds".into()),
        ..Default::default()
    });
    let mut resolved_chat = side_chat("resolved");
    resolved_chat.id = "c3".into();
    resolved_chat.title = "Tools window".into();
    resolved_chat.position = 2;
    resolved_chat.resolved_at = Some("2026-12-23T08:30:00Z".into());

    let mut state = live(artifact("doc", BRIEF));
    state.features.chats.artifact_side_chats = vec![open_chat, second_chat, resolved_chat];
    let mut app = harness(state);
    shots(&mut app, "focus-reader-rest");
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "comments-rail" },
            { "op": "assert_absent", "test_id": "artifact-chat" },
            { "op": "assert_node", "test_id": "artifact-notes-chip", "label_contains": "2 notes" },
            { "op": "assert_node", "test_id": "artifact-history-toggle", "label_contains": "History (1)" },
        ]),
    );
    click(&mut app, "artifact-notes-chip");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-chat" },
            { "op": "assert_node", "test_id": "artifact-notes-chip", "label_contains": "1 / 2 notes" },
        ]),
    );
    assert_eq!(
        click(&mut app, "note-next"),
        document(DocumentAction::StepSideChat {
            artifact_id: "brief".into(),
            delta: 1,
        })
    );
    assert_eq!(
        click(&mut app, "note-resolve-toggle"),
        document(DocumentAction::ResolveSideChat {
            artifact_id: "brief".into(),
            chat_id: "c2".into(),
        })
    );
    click(&mut app, "artifact-history-toggle");
    shots(&mut app, "history-pane");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "artifact-history-pane" },
            { "op": "assert_node", "test_id": "history-note-c3" },
        ]),
    );
    click(&mut app, "history-note-c3");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "note-resolved-footer" },
            { "op": "assert_node", "test_id": "note-reopen-btn" },
        ]),
    );
    assert_eq!(
        click(&mut app, "note-reopen-btn"),
        document(DocumentAction::ReopenSideChat {
            artifact_id: "brief".into(),
            chat_id: "c3".into(),
        })
    );
}

#[test]
fn proposed_fix_apply_shows_resolve_action_card_and_commits_history() {
    let mut chat = side_chat("open");
    chat.messages = vec![
        OrchArtifactSideChatMessage {
            id: "m1".into(),
            chat_id: "c1".into(),
            role: "user".into(),
            content: "17:30 is too early".into(),
            ..Default::default()
        },
        OrchArtifactSideChatMessage {
            id: "m2".into(),
            chat_id: "c1".into(),
            role: "assistant".into(),
            content: "Updated closing time to 18:00.".into(),
            ..Default::default()
        },
    ];
    chat.edits = vec![OrchArtifactSideChatEdit {
        id: "e1".into(),
        summary: "Extend closing time to 18:00".into(),
        content_edits: vec![OrchPlanEdit {
            section_heading: Some("Opening hours".into()),
            before: "closes at 17:30".into(),
            after: "closes at 18:00".into(),
        }],
        message_id: Some("m2".into()),
        ..Default::default()
    }];
    let mut app = harness(discussing(chat.clone()));
    click(&mut app, "artifact-notes-chip");
    shots(&mut app, "proposed-fix");
    let frame = app.render_frame().unwrap();
    assert!(
        frame
            .ui_tree
            .nodes
            .iter()
            .any(|node| node.label.contains("closes at 17:30")),
        "document stays on HEAD until Apply is clicked"
    );
    assert_eq!(
        click(&mut app, "artifact-edit-e1-apply"),
        document(DocumentAction::ApplySideChatEdit {
            artifact_id: "brief".into(),
            chat_id: "c1".into(),
            edit_id: Some("e1".into()),
            keep_open: true,
        })
    );

    let mut applied_chat = chat;
    applied_chat.edits[0].applied_at = Some("2026-12-23T08:05:00Z".into());
    applied_chat.edits[0].applied_revision_id = Some("rev_4".into());
    applied_chat.anchor.as_mut().unwrap().text = Some("closes at 18:00".into());
    let updated_content = BRIEF.replace("17:30", "18:00");
    let mut updated_art = artifact("doc", &updated_content);
    updated_art.version = 4;
    updated_art.edited_by_user = true;
    let mut rev4 = revision(4, "user", &updated_content);
    rev4.id = "rev_4".into();
    rev4.summary = Some("Extend closing time to 18:00".into());
    rev4.side_chat_id = Some("c1".into());
    rev4.content_edits = applied_chat.edits[0].content_edits.clone();

    let cmd: ApiCommand = ArtifactCommand::ApplySideChatEdit {
        artifact_id: "brief".into(),
        chat_id: "c1".into(),
        body: ApplyArtifactSideChatBody {
            edit_id: Some("e1".into()),
            keep_open: true,
        },
    }
    .into();
    app.state_mut().apply_response(
        &cmd,
        ApiResponse::Artifact(ArtifactReply::ApplySideChatEdit(Box::new(
            ApplyArtifactSideChatResponse {
                artifact: updated_art,
                side_chat: applied_chat,
                revision: Some(rev4),
                rebased_side_chats: vec![],
                file_synced: false,
                file_sync_error: None,
            },
        ))),
    );
    shots(&mut app, "applied-resolve-card");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "note-resolve-card" },
            { "op": "assert_node", "test_id": "note-resolve-confirm" },
        ]),
    );
    assert_eq!(
        click(&mut app, "note-resolve-confirm"),
        document(DocumentAction::ResolveSideChat {
            artifact_id: "brief".into(),
            chat_id: "c1".into(),
        })
    );
}

fn revision(version: i64, author: &str, content: &str) -> OrchArtifactRevision {
    OrchArtifactRevision {
        id: format!("r{version}"),
        artifact_id: "brief".into(),
        version,
        author: author.into(),
        title: "Returns desk brief".into(),
        content: Some(content.into()),
        summary: Some(format!("Edit {version}")),
        created_at: "2026-12-23T08:00:00Z".into(),
        ..Default::default()
    }
}

fn with_history(kind: &str, content: &str, earlier: &str) -> AppState {
    let mut state = live(artifact(kind, content));
    let revisions = &mut state.features.artifacts.revisions;
    revisions.insert(
        "brief".into(),
        vec![revision(3, "agent", content), revision(2, "user", earlier)],
    );
    state
}

#[test]
fn an_earlier_revision_is_compared_and_restored() {
    let earlier = BRIEF.replace("17:30", "16:00");
    let mut app = harness(with_history("doc", BRIEF, &earlier));
    shots(&mut app, "history-closed");
    click(&mut app, "artifact-history-toggle");
    shots(&mut app, "history");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "history-commit-3-restore" }]),
    );
    assert_eq!(
        click(&mut app, "history-commit-2-compare"),
        document(DocumentAction::Compare {
            artifact_id: "brief".into(),
            version: Some(2),
        })
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "compare-title", "label_contains": "earlier commit" },
        ]),
    );
    shots(&mut app, "compare");
    click(&mut app, "compare-close");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-compare" }]),
    );
    assert_eq!(
        click(&mut app, "history-commit-2-restore"),
        document(DocumentAction::Restore {
            artifact_id: "brief".into(),
            version: 2,
        })
    );
}

#[test]
fn text_that_is_not_markdown_is_compared_side_by_side() {
    let now = "open = 9\nclose = 17\n";
    let mut app = harness(with_history("json", now, "open = 9\nclose = 16\n"));
    click(&mut app, "artifact-history-toggle");
    click(&mut app, "history-commit-2-compare");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "compare-previous-pane" },
            { "op": "assert_node", "test_id": "compare-current-pane" },
        ]),
    );
    shots(&mut app, "compare-panes");
}

fn drag_across(app: &mut TestHarness<impl ViewRenderer>, needle: &str) {
    run(app, json!([{ "op": "wait", "seconds": 0.5 }]));
    let frame = app.render_frame().unwrap();
    let nodes = &frame.ui_tree.nodes;
    let node = nodes
        .iter()
        .find(|node| node.label.contains(needle))
        .unwrap_or_else(|| panic!("{needle} is on screen"));
    let rect = node.bounds;
    let y = rect.y + rect.height / 2.0;
    let (from, to) = (
        Point::new(rect.x + 1.0, y),
        Point::new(rect.right() - 1.0, y),
    );
    app.send(InputEvent::PointerMove(from)).unwrap();
    app.send(InputEvent::PointerDown {
        point: from,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    })
    .unwrap();
    app.send(InputEvent::PointerMove(to)).unwrap();
    app.send(InputEvent::PointerUp {
        point: to,
        button: PointerButton::Primary,
    })
    .unwrap();
}

#[test]
fn a_selected_passage_is_annotated() {
    let mut app = harness(live(artifact("doc", BRIEF)));
    drag_across(&mut app, "Larger refunds go back");
    shots(&mut app, "selection");
    assert_eq!(
        click(&mut app, "artifact-annotate"),
        document(DocumentAction::DiscussPassage {
            artifact_id: "brief".into(),
            text: "Larger refunds go back to the card.".into(),
            heading: None,
        })
    );
}

fn side_chat(status: &str) -> OrchArtifactSideChat {
    OrchArtifactSideChat {
        id: "c1".into(),
        artifact_id: "brief".into(),
        task_id: "t1".into(),
        title: "Opening hours".into(),
        anchor_kind: "text".into(),
        anchor: Some(OrchSideChatQuote {
            id: "q1".into(),
            kind: "text".into(),
            label: "Opening hours".into(),
            text: Some("closes at 17:30".into()),
            section_heading: Some("Opening hours".into()),
            ..Default::default()
        }),
        status: status.into(),
        created_at: "2026-12-23T08:00:00Z".into(),
        ..Default::default()
    }
}

fn discussing(chat: OrchArtifactSideChat) -> AppState {
    let mut state = live(artifact("doc", BRIEF));
    state.features.chats.artifact_side_chats = vec![chat];
    state
}

#[test]
fn a_cut_off_side_chat_reply_stays_and_says_it_was_not_finished() {
    let mut state = discussing(side_chat("open"));
    let target = StreamTarget::ArtifactSideChat {
        chat_id: "c1".into(),
    };
    state
        .features
        .chats
        .drafts
        .insert(target.key(), "Stay open later".into());
    state.apply_action(
        document(DocumentAction::SendSideChat {
            artifact_id: "brief".into(),
            chat_id: "c1".into(),
        })
        .unwrap(),
    );
    state.apply_stream_event(&target, StreamEvent::Delta("The desk would".into()));
    state.apply_stream_end(&target, Err(roger_state::ApiError::local("lost")));
    let mut app = harness(state);
    click(&mut app, "artifact-notes-chip");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "chat-interrupted" }]),
    );
    let frame = app.render_frame().unwrap();
    assert!(frame
        .ui_tree
        .nodes
        .iter()
        .any(|node| node.label == "The desk would"));
}

#[test]
fn side_chat_working_status_wraps_within_the_pane() {
    let mut state = discussing(side_chat("open"));
    let target = StreamTarget::ArtifactSideChat {
        chat_id: "c1".into(),
    };
    state
        .features
        .chats
        .drafts
        .insert(target.key(), "Inspect this".into());
    state.apply_action(
        document(DocumentAction::SendSideChat {
            artifact_id: "brief".into(),
            chat_id: "c1".into(),
        })
        .unwrap(),
    );
    let long_thought = "Reviewing_very_long_unbroken_artifact_side_chat_working_status_text_that_must_wrap_cleanly_inside_pane";
    state.apply_stream_event(&target, StreamEvent::Thought(long_thought.into()));
    let mut app = harness(state);
    click(&mut app, "artifact-notes-chip");
    let frame = app.render_frame().unwrap();
    let pane = frame.ui_tree.find_by_test_id("artifact-chat").unwrap();
    let status = frame
        .ui_tree
        .find_by_test_id("artifact-chat-status")
        .unwrap();
    let expected_status: String = long_thought.chars().take(100).collect();
    let (bounds, style) = frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::Text {
                bounds,
                text,
                style,
            } if text == &expected_status => Some((bounds, style)),
            _ => None,
        })
        .expect("artifact side chat status paint command");
    assert!(style.wrap, "artifact side chat status must wrap");
    assert!(
        status.bounds.right() <= pane.bounds.right() + 0.5,
        "status overflows pane: {:?} vs {:?}",
        status.bounds,
        pane.bounds
    );
    assert!(
        bounds.height > style.size * style.line_height * 1.5,
        "expected wrapped status height, got {:?}",
        bounds
    );
}

#[test]
fn a_side_chat_edits_a_branch_that_is_applied_or_discarded() {
    let mut chat = side_chat("open");
    chat.draft_content = Some(BRIEF.replace("17:30", "18:00"));
    let message = |id: &str, role: &str, content: &str| OrchArtifactSideChatMessage {
        id: id.into(),
        chat_id: "c1".into(),
        role: role.into(),
        content: content.into(),
        ..Default::default()
    };
    chat.messages = vec![
        message("m1", "user", "Stay open later"),
        message("m2", "assistant", "The desk now closes at **18:00**."),
    ];
    chat.edits = vec![OrchArtifactSideChatEdit {
        id: "e1".into(),
        summary: "Closing time moved to 18:00".into(),
        content_edits: vec![OrchPlanEdit {
            section_heading: Some("Opening hours".into()),
            before: "closes at 17:30".into(),
            after: "closes at 18:00".into(),
        }],
        message_id: Some("m2".into()),
        ..Default::default()
    }];
    let mut app = harness(discussing(chat));
    click(&mut app, "artifact-notes-chip");
    shots(&mut app, "side-chat");
    let ids = || ("brief".to_string(), "c1".to_string());
    let (artifact_id, chat_id) = ids();
    assert_eq!(
        click(&mut app, "artifact-edit-e1-dismiss"),
        document(DocumentAction::UndoEdit {
            artifact_id,
            chat_id,
            edit_id: "e1".into(),
            undone: true,
        })
    );
    let (artifact_id, chat_id) = ids();
    assert_eq!(
        click(&mut app, "artifact-edit-e1-apply"),
        document(DocumentAction::ApplySideChatEdit {
            artifact_id,
            chat_id,
            edit_id: Some("e1".into()),
            keep_open: true,
        })
    );
    click(&mut app, "artifact-chat-close");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "artifact-chat" }]),
    );
}

#[test]
fn a_new_side_chat_takes_a_starter_and_sends_it() {
    let mut app = harness(discussing(side_chat("open")));
    click(&mut app, "artifact-notes-chip");
    shots(&mut app, "side-chat-empty");
    click(&mut app, "artifact-chat-starter-0");
    let drafts = &app.state().features.chats.drafts;
    assert_eq!(drafts.len(), 1);
    click(&mut app, "artifact-chat-model-button");
    shots(&mut app, "side-chat-models");
    run(&mut app, json!([{ "op": "press_key", "key": "escape" }]));
}

#[test]
fn a_picked_passage_is_quoted_in_a_side_chat() {
    let mut app = harness(discussing(side_chat("open")));
    drag_across(&mut app, "Larger refunds go back");
    let action = click(&mut app, "artifact-annotate");
    assert_eq!(
        action,
        document(DocumentAction::DiscussPassage {
            artifact_id: "brief".into(),
            text: "Larger refunds go back to the card.".into(),
            heading: None,
        })
    );
    shots(&mut app, "side-chat-quoted");
}

#[test]
fn a_documents_file_can_be_opened_revealed_copied_and_saved() {
    let mut stored = artifact("doc", BRIEF);
    stored.path = Some("/srv/orchard/returns-brief.md".into());
    let mut state = live(stored);
    let contents = &mut state.features.artifacts.contents;
    contents.insert(
        "brief".into(),
        ArtifactContentResponse {
            content: Some(BRIEF.into()),
            disk_path: Some("/srv/orchard/returns-brief.md".into()),
            ..Default::default()
        },
    );
    let mut app = harness(state);
    shots(&mut app, "file-actions");
    let brief = || "brief".to_string();
    assert_eq!(
        click(&mut app, "artifact-open-file"),
        document(DocumentAction::OpenExternally(brief()))
    );
    assert_eq!(
        click(&mut app, "artifact-reveal"),
        document(DocumentAction::Reveal(brief()))
    );
    assert_eq!(
        click(&mut app, "artifact-copy"),
        document(DocumentAction::Copy(brief()))
    );
    assert_eq!(app.state().status_toast.as_deref(), Some("Copied"));
    assert_eq!(
        click(&mut app, "artifact-save-file"),
        document(DocumentAction::SaveToDisk(brief()))
    );
}

#[test]
fn a_linked_picture_can_be_opened_in_the_browser() {
    let stored = artifact("image", "https://orchard.example/plan.png");
    let mut app = harness(live(stored));
    let action = click(&mut app, "artifact-open-url");
    assert_eq!(
        action,
        Some(UiAction::Native(NativeAction::OpenExternal(
            "https://orchard.example/plan.png".into()
        )))
    );
}

const FLOW: &str = "flowchart LR\n  Desk --> Till\n  Till --> Receipt\n";

#[test]
fn a_diagram_fills_the_reading_view_with_its_source_in_an_isolated_page() {
    let mut app = harness(live(artifact("mermaid", FLOW)));
    shots(&mut app, "diagram");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "artifact-mode-read", "label_contains": "Diagram" }]),
    );
    let frame = app.render_frame().unwrap();
    let surface = frame
        .web_surfaces
        .iter()
        .find(|surface| surface.id == "artifact-diagram-brief")
        .expect("the diagram has a page");
    assert!(surface.bounds.width > 600.0 && surface.bounds.height > 400.0);
    let WebContent::Diagram { source, colors, .. } = &surface.content else {
        panic!("not a diagram page");
    };
    assert_eq!(source, FLOW);
    assert!(colors.background.starts_with('#') && colors.background.len() == 9);
    click(&mut app, "artifact-mode-split");
    shots(&mut app, "diagram-split");
    let frame = app.render_frame().unwrap();
    let preview = frame
        .web_surfaces
        .iter()
        .find(|surface| surface.id == "artifact-diagram-brief")
        .expect("the preview has a page");
    assert!(preview.bounds.width > 200.0 && preview.bounds.height > 200.0);
}

#[test]
fn cmd_clicking_a_side_chat_quote_scrolls_the_artifact_to_its_section() {
    let mut long_doc = String::from("# Policy\n\n");
    for i in 1..=25 {
        long_doc.push_str(&format!(
            "## Clause {i}\n\nStandard store policy paragraph number {i} with extra words.\n\n"
        ));
    }
    long_doc.push_str("## Final Refunds\n\nLarger refunds go back to the card immediately.\n");

    let mut state = live(artifact("doc", &long_doc));
    let mut chat = side_chat("open");
    chat.anchor = Some(OrchSideChatQuote {
        id: "q_anchor".into(),
        kind: "text".into(),
        label: "Larger refunds go back to the card immediately.".into(),
        text: Some("Larger refunds go back to the card immediately.".into()),
        section_heading: Some("Final Refunds".into()),
        ..Default::default()
    });
    let create_cmd = roger_protocol::ApiCommand::Artifact(
        roger_protocol::ArtifactCommand::CreateSideChat {
            artifact_id: "brief".into(),
            body: roger_protocol::CreateArtifactSideChatBody::default(),
        },
    );
    state.apply_response(
        &create_cmd,
        roger_protocol::ApiResponse::Artifact(roger_protocol::ArtifactReply::CreateSideChat(
            Box::new(roger_protocol::ArtifactSideChatResponse { side_chat: chat }),
        )),
    );

    let mut app = harness(state);
    app.set_viewport(Size::new(1400.0, 620.0));
    let frame = app.render_frame().unwrap();
    assert!(frame.ui_tree.find_by_test_id("artifact-chat-quote").is_none());
    let before = frame
        .interaction
        .scroll("artifact-read-brief")
        .map_or(0.0, |s| s.offset.y);
    assert_eq!(before, 0.0);

    let field_id = roger_state::fields::chat_field(
        &roger_protocol::StreamTarget::ArtifactSideChat {
            chat_id: "c1".into(),
        },
    );
    let composer_bounds = frame
        .ui_tree
        .find_by_test_id(&field_id)
        .expect("artifact side chat composer")
        .bounds;
    app.cmd_click_point(roger_core::Point::new(
        composer_bounds.x + 24.0,
        composer_bounds.y + composer_bounds.height / 2.0,
    ))
    .unwrap();
    let frame = app.render_frame().unwrap();
    let after = frame
        .interaction
        .scroll("artifact-read-brief")
        .map_or(0.0, |s| s.offset.y);
    assert!(
        after > 100.0,
        "expected artifact scroll to move to quoted section, got {after}"
    );
    assert_eq!(
        app.state().features.chats.highlighted_quote.as_deref(),
        Some("Larger refunds go back to the card immediately.")
    );
}

#[test]
fn artifact_viewer_hides_bottom_followup_bar_and_supports_zoom_controls() {
    let mut app = harness(live(artifact("mermaid", FLOW)));
    app.set_viewport(Size::new(2560.0, 1080.0));
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "inspector-input" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "100%" },
            { "op": "click", "test_id": "artifact-zoom-in" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "125%" },
            { "op": "click", "test_id": "artifact-zoom-in" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "150%" },
            { "op": "click", "test_id": "artifact-zoom-reset" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "100%" },
            { "op": "click", "test_id": "artifact-zoom-out" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "75%" }
        ]),
    );
    let effects = app.take_effects();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            roger_state::BackendEffect::Native(roger_core::NativeAction::PostWebMessage { surface_id, json })
                if surface_id == "artifact-diagram-brief" && json.contains("roger:diagram-zoom")
        )),
        "zooming a diagram should post a zoom message to its web surface"
    );

    click(&mut app, "inspector-tab-activity");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "inspector-input" }]),
    );

    let mut design_app = harness(live(artifact("design", "<div>Mockup</div>")));
    design_app.set_viewport(Size::new(2560.0, 1080.0));
    run(
        &mut design_app,
        json!([
            { "op": "assert_absent", "test_id": "inspector-input" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "100%" },
            { "op": "click", "test_id": "design-tablet" },
            { "op": "click", "test_id": "artifact-zoom-in" },
            { "op": "assert_node", "test_id": "artifact-zoom-reset", "label_contains": "125%" }
        ]),
    );
    let zoomed = design_app.render_frame().unwrap();
    let surface = zoomed
        .web_surfaces
        .iter()
        .find(|s| s.id == "artifact-design-brief")
        .expect("design preview surface");
    assert!((surface.zoom - 1.25).abs() < 0.01);
    let frame_bounds = zoomed
        .ui_tree
        .find_by_test_id("design-frame")
        .unwrap()
        .bounds;
    assert!(
        frame_bounds.width > 768.0,
        "tablet frame should widen when zoomed on ultrawide: {frame_bounds:?}"
    );
}
