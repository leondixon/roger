use super::*;
use crate::logic::threads::artifact_save::artifact_save_filename;
use crate::ConnectionStatus;
use roger_core::{ArtifactsAction, InspectorTab, UiAction, UiCommand};
use roger_protocol::{
    ApiResponse, Attachment, OrchArtifactRevision, ReviewReply, StreamEvent, TaskReply,
    UpdateArtifactResponse,
};

fn artifact(kind: &str, path: Option<&str>) -> OrchArtifact {
    OrchArtifact {
        id: "doc".into(),
        task_id: "t1".into(),
        kind: kind.into(),
        title: "Release notes".into(),
        path: path.map(str::to_string),
        content: Some("# Notes\n\nShip on Monday.\n".into()),
        version: 2,
        ..Default::default()
    }
}

fn live(kind: &str, path: Option<&str>) -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:1", false);
    state.connection = ConnectionStatus::Connected;
    state.artifacts.push(artifact(kind, path));
    state.features.artifacts.open = Some("doc".into());
    state
}

fn apply(state: &mut AppState, action: DocumentAction) -> Option<BackendEffect> {
    state.apply_action(UiAction::from(ArtifactsAction::Document(action)))
}

fn command(effect: Option<BackendEffect>) -> ApiCommand {
    match effect {
        Some(BackendEffect::Api(command)) => *command,
        other => panic!("expected a command, got {other:?}"),
    }
}

fn queued(state: &mut AppState) -> Vec<ApiCommand> {
    let effects = state.take_effects();
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .collect()
}

fn edit(state: &mut AppState, text: &str) {
    state.apply_action(UiAction::from(ArtifactsAction::Edit {
        artifact_id: "doc".into(),
        text: text.into(),
    }));
}

fn save(state: &mut AppState) -> Option<BackendEffect> {
    state.apply_action(UiAction::from(ArtifactsAction::Save("doc".into())))
}

fn update_of(content: &str) -> ApiCommand {
    ArtifactCommand::Update {
        artifact_id: "doc".into(),
        body: UpdateArtifactBody {
            content: Some(content.into()),
            summary: Some("Edited spec".into()),
            sync_to_file: Some(true),
            ..Default::default()
        },
    }
    .into()
}

fn read_file() -> ApiCommand {
    ReviewCommand::ReadFile {
        task_id: "t1".into(),
        path: "/work/notes.md".into(),
    }
    .into()
}

fn disk_says(state: &mut AppState, content: Option<&str>, truncated: bool) {
    let file = TaskFileResponse {
        path: "/work/notes.md".into(),
        display_path: "notes.md".into(),
        content: content.map(str::to_string),
        truncated,
    };
    state.apply_response(
        &read_file(),
        ApiResponse::Review(ReviewReply::ReadFile(Box::new(file))),
    );
}

#[test]
fn typing_the_saved_text_back_clears_the_unsaved_marker() {
    let mut state = live("spec", None);
    edit(&mut state, "# Notes\n\nShip on Friday.\n");
    assert!(state.is_artifact_dirty("doc"));
    edit(&mut state, "# Notes\n\nShip on Monday.\n");
    assert!(!state.is_artifact_dirty("doc"));
}

#[test]
fn a_document_without_a_file_is_saved_as_typed() {
    let mut state = live("spec", None);
    edit(&mut state, "new text");
    assert_eq!(command(save(&mut state)), update_of("new text"));
    assert!(state.features.artifacts.documents.is_saving("doc"));
}

#[test]
fn a_file_is_read_before_it_is_written() {
    let mut state = live("spec", Some("/work/notes.md"));
    edit(&mut state, "new text");
    assert_eq!(command(save(&mut state)), read_file());
    disk_says(
        &mut state,
        Some("# Notes\r\n\r\nShip on Monday.\r\n"),
        false,
    );
    assert_eq!(queued(&mut state), [update_of("new text")]);
}

#[test]
fn a_changed_file_is_reported_and_not_written() {
    let mut state = live("spec", Some("/work/notes.md"));
    edit(&mut state, "new text");
    save(&mut state);
    disk_says(&mut state, Some("someone else wrote this"), false);
    assert!(queued(&mut state).is_empty());
    assert_eq!(
        state.document_conflict("doc"),
        Some(Conflict::FileChanged("someone else wrote this".into()))
    );
    assert_eq!(state.document_text("doc"), Some("new text"));

    let overwrite = apply(&mut state, DocumentAction::Overwrite("doc".into()));
    assert_eq!(command(overwrite), update_of("new text"));
    assert_eq!(state.document_conflict("doc"), None);
}

#[test]
fn the_files_version_can_be_taken_instead() {
    let mut state = live("spec", Some("/work/notes.md"));
    edit(&mut state, "new text");
    save(&mut state);
    disk_says(&mut state, Some("someone else wrote this"), false);
    apply(&mut state, DocumentAction::UseFile("doc".into()));
    assert_eq!(state.document_text("doc"), Some("someone else wrote this"));
    assert_eq!(state.document_conflict("doc"), None);
}

#[test]
fn the_save_shortcut_saves_only_unsaved_edits_on_screen() {
    let mut state = live("spec", None);
    state.tasks = vec![serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "t", "project_id": "p"
    }))
    .unwrap()];
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Artifacts,
    });
    assert_eq!(state.artifact_save_shortcut(), None);
    edit(&mut state, "mine");
    assert_eq!(
        state.artifact_save_shortcut(),
        Some(ArtifactsAction::Save("doc".into()).into())
    );
}

#[test]
fn a_file_too_large_to_compare_is_not_written() {
    let mut state = live("spec", Some("/work/notes.md"));
    edit(&mut state, "new text");
    save(&mut state);
    disk_says(&mut state, Some("# Notes"), true);
    assert!(queued(&mut state).is_empty());
    assert!(matches!(
        state.document_conflict("doc"),
        Some(Conflict::Unverified(_))
    ));
}

#[test]
fn a_missing_file_is_written() {
    let mut state = live("spec", Some("/work/notes.md"));
    edit(&mut state, "new text");
    save(&mut state);
    let mut error = ApiError::local("No such file");
    error.status = Some(404);
    state.apply_failure(&read_file(), &error);
    assert_eq!(queued(&mut state), [update_of("new text")]);
}

#[test]
fn a_newer_version_blocks_the_save_until_it_is_overwritten() {
    let mut state = live("spec", None);
    edit(&mut state, "mine");
    state.artifacts[0].version = 3;
    state.artifacts[0].content = Some("theirs".into());
    assert_eq!(
        state.document_conflict("doc"),
        Some(Conflict::NewVersion(3))
    );
    assert_eq!(save(&mut state), None);
    assert!(queued(&mut state).is_empty());

    let overwrite = apply(&mut state, DocumentAction::Overwrite("doc".into()));
    assert_eq!(command(overwrite), update_of("mine"));
}

#[test]
fn a_finished_save_reports_the_version_and_keeps_later_typing() {
    let mut state = live("spec", None);
    edit(&mut state, "first");
    save(&mut state);
    edit(&mut state, "second");
    let mut saved = artifact("spec", None);
    saved.version = 3;
    saved.content = Some("first".into());
    let reply = UpdateArtifactResponse {
        artifact: saved,
        file_synced: true,
        file_sync_error: None,
    };
    state.apply_response(
        &update_of("first"),
        ApiResponse::Artifact(ArtifactReply::Update(Box::new(reply))),
    );
    assert_eq!(state.document_text("doc"), Some("second"));
    assert_eq!(state.document_conflict("doc"), None);
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Saved v3 & synced to file")
    );
}

#[test]
fn read_only_mode_saves_nothing() {
    let mut state = live("spec", Some("/work/notes.md"));
    state.read_only = true;
    edit(&mut state, "mine");
    assert_eq!(save(&mut state), None);
}

#[test]
fn restore_waits_for_unsaved_edits() {
    let mut state = live("spec", None);
    let restore = DocumentAction::Restore {
        artifact_id: "doc".into(),
        version: 1,
    };
    edit(&mut state, "mine");
    assert_eq!(apply(&mut state, restore.clone()), None);
    state.apply_action(UiAction::from(ArtifactsAction::Discard("doc".into())));
    assert_eq!(
        command(apply(&mut state, restore)),
        ArtifactCommand::RestoreRevision {
            artifact_id: "doc".into(),
            version: 1,
        }
        .into()
    );
}

#[test]
fn comparing_marks_what_changed_and_keeps_old_texts_out_of_the_view_copy() {
    let mut state = live("spec", None);
    let revision = OrchArtifactRevision {
        id: "r1".into(),
        artifact_id: "doc".into(),
        version: 1,
        author: "user".into(),
        content: Some("# Notes\n\nShip on Sunday.\n".into()),
        ..Default::default()
    };
    let revisions = &mut state.features.artifacts.revisions;
    revisions.insert("doc".into(), vec![revision]);
    apply(
        &mut state,
        DocumentAction::Compare {
            artifact_id: "doc".into(),
            version: Some(1),
        },
    );
    let compare = state.features.artifacts.documents.comparison("doc");
    let compare = compare.expect("a comparison");
    assert!(compare.by_user);
    assert!(compare.diff.as_ref().is_some_and(PlanDiff::has_diff));

    state.features.artifacts.trim_documents_for_view();
    assert_eq!(state.features.artifacts.revisions["doc"][0].content, None);
}

fn comment(id: &str, status: &str) -> OrchArtifactAnnotation {
    OrchArtifactAnnotation {
        id: id.into(),
        artifact_id: "doc".into(),
        body: format!("about {id}"),
        status: status.into(),
        ..Default::default()
    }
}

#[test]
fn a_new_comment_carries_the_quoted_passage() {
    let mut state = live("spec", None);
    apply(
        &mut state,
        DocumentAction::QuoteSelection {
            artifact_id: "doc".into(),
            quote: "Ship on Monday.".into(),
            heading: Some("Notes".into()),
        },
    );
    let fields = &mut state.features.shell.fields;
    fields.insert(note_input_id("doc"), "a note in progress".into());
    fields.insert(quote_input_id("doc"), "why then?".into());
    let effect = apply(&mut state, DocumentAction::AddQuoteComment("doc".into()));
    let ApiCommand::Artifact(ArtifactCommand::CreateAnnotation { body, .. }) = command(effect)
    else {
        panic!("expected a new comment");
    };
    assert_eq!(body.body, "why then?");
    assert_eq!(body.quote.as_deref(), Some("Ship on Monday."));
    assert_eq!(body.heading.as_deref(), Some("Notes"));
    assert_eq!(state.field_text(&quote_input_id("doc")), "");
    assert_eq!(
        state.field_text(&note_input_id("doc")),
        "a note in progress"
    );
}

#[test]
fn a_picked_passage_is_filed_under_the_heading_above_it() {
    let spec = "# Plan\n\n## Launch\n\n```sh\n# not a heading\n```\n\nShip on **Monday**.\n";
    let mut state = live("spec", None);
    state.artifacts[0].content = Some(spec.into());
    apply(
        &mut state,
        DocumentAction::QuoteSelection {
            artifact_id: "doc".into(),
            quote: "Ship on Monday.".into(),
            heading: None,
        },
    );
    let quote = state.features.artifacts.documents.quote.as_ref();
    assert_eq!(quote.unwrap().heading.as_deref(), Some("Launch"));
    apply(&mut state, DocumentAction::CancelQuote);
    assert!(state.features.artifacts.documents.quote.is_none());
}

#[test]
fn comment_buttons_change_the_comment_shown() {
    let mut state = live("spec", None);
    let annotations = &mut state.features.artifacts.annotations;
    annotations.insert("doc".into(), vec![comment("a", "open")]);
    let status = apply(
        &mut state,
        DocumentAction::SetCommentStatus {
            annotation_id: "a".into(),
            status: "resolved".into(),
        },
    );
    assert_eq!(
        command(status),
        ArtifactCommand::UpdateAnnotation {
            annotation_id: "a".into(),
            body: UpdateAnnotationBody {
                status: Some("resolved".into()),
                ..Default::default()
            },
        }
        .into()
    );

    let focus = apply(&mut state, DocumentAction::EditComment("a".into()));
    assert!(matches!(
        focus,
        Some(BackendEffect::Ui(UiCommand::Focus { .. }))
    ));
    assert_eq!(state.field_text(COMMENT_EDIT_FIELD), "about a");
    state
        .features
        .shell
        .fields
        .insert(COMMENT_EDIT_FIELD.into(), "reworded".into());
    assert_eq!(
        command(apply(&mut state, DocumentAction::SaveComment)),
        ArtifactCommand::UpdateAnnotation {
            annotation_id: "a".into(),
            body: UpdateAnnotationBody {
                body: Some("reworded".into()),
                attachments: Some(Vec::new()),
                ..Default::default()
            },
        }
        .into()
    );

    let delete = apply(&mut state, DocumentAction::DeleteComment("a".into()));
    assert_eq!(
        command(delete),
        ArtifactCommand::DeleteAnnotation {
            annotation_id: "a".into()
        }
        .into()
    );

    let mut with_att = comment("c_att", "open");
    with_att.attachments = vec![Attachment {
        id: "att-existing".into(),
        original_name: "orig.png".into(),
        ..Default::default()
    }];
    state
        .features
        .artifacts
        .annotations
        .insert("doc".into(), vec![with_att]);
    apply(&mut state, DocumentAction::EditComment("c_att".into()));
    let draft = comment_edit_draft("c_att");
    assert_eq!(state.ready_attachments(&draft).len(), 1);
    let new_file = Attachment {
        id: "att-new".into(),
        original_name: "extra.txt".into(),
        ..Default::default()
    };
    state.apply_action(UiAction::DropFiles {
        target: crate::fields::files_target(&draft),
        paths: vec!["/tmp/extra.txt".into()],
    });
    let new_key = state.features.composer.extras[&draft]
        .attachments
        .last()
        .unwrap()
        .key
        .clone();
    state.apply_upload(&draft, &new_key, Ok(new_file));
    let saved = command(apply(&mut state, DocumentAction::SaveComment));
    assert!(matches!(
        saved,
        ApiCommand::Artifact(ArtifactCommand::UpdateAnnotation { annotation_id, body })
            if annotation_id == "c_att"
                && body.attachments.as_ref().is_some_and(|a| a.len() == 2)
    ));
}

#[test]
fn open_comments_are_marked_sent_only_after_the_thread_has_them() {
    let mut state = live("spec", None);
    let mut with_file = comment("a", "open");
    with_file.attachments = vec![Attachment {
        id: "shot".into(),
        ..Default::default()
    }];
    let annotations = &mut state.features.artifacts.annotations;
    annotations.insert("doc".into(), vec![with_file, comment("b", "resolved")]);
    let effect = apply(&mut state, DocumentAction::SendComments("doc".into()));
    let sent = command(effect);
    let ApiCommand::Task(TaskCommand::Send { task_id, body }) = &sent else {
        panic!("expected a message");
    };
    assert_eq!(task_id, "t1");
    assert!(body.content.contains("about a"));
    assert!(!body.content.contains("about b"));
    assert_eq!(body.attachments.len(), 1);
    assert!(queued(&mut state).is_empty());

    state.apply_response(
        &sent,
        ApiResponse::Task(TaskReply::Send(Default::default())),
    );
    let marked: ApiCommand = ArtifactCommand::MarkAnnotationsSent {
        artifact_id: "doc".into(),
        ids: Some(vec!["a".into()]),
    }
    .into();
    assert!(queued(&mut state).contains(&marked));
}

#[test]
fn comments_that_could_not_be_sent_stay_open() {
    let mut state = live("spec", None);
    let annotations = &mut state.features.artifacts.annotations;
    annotations.insert("doc".into(), vec![comment("a", "open")]);
    let sent = command(apply(
        &mut state,
        DocumentAction::SendComments("doc".into()),
    ));
    state.apply_failure(&sent, &ApiError::local("offline"));
    assert_eq!(
        state.status_toast.as_deref(),
        Some("Couldn't send the comments: offline")
    );
    assert!(apply(&mut state, DocumentAction::SendComments("doc".into())).is_some());
}

#[test]
fn copy_takes_what_is_on_screen() {
    let mut state = live("spec", None);
    edit(&mut state, "draft text");
    assert_eq!(
        apply(&mut state, DocumentAction::Copy("doc".into())),
        Some(BackendEffect::Native(NativeAction::CopyText(
            "draft text".into()
        )))
    );
}

#[test]
fn save_to_disk_downloads_under_the_artifact_name() {
    let mut state = live("spec", None);
    let effect = apply(&mut state, DocumentAction::SaveToDisk("doc".into()));
    let Some(BackendEffect::Native(NativeAction::SaveAttachment { url, filename })) = effect else {
        panic!("expected a download");
    };
    assert_eq!(url, artifact_download_path("doc"));
    assert_eq!(filename, Some(artifact_save_filename(&state.artifacts[0])));
}

fn side_chat(state: &mut AppState, id: &str) {
    state.upsert_artifact_side_chat(OrchArtifactSideChat {
        id: id.into(),
        artifact_id: "doc".into(),
        task_id: "t1".into(),
        status: "open".into(),
        draft_content: Some("branch text".into()),
        ..Default::default()
    });
}

#[test]
fn the_side_chat_button_opens_a_chat_or_makes_one() {
    let mut state = live("spec", None);
    let toggle = || DocumentAction::ToggleSideChat("doc".into());
    let ApiCommand::Artifact(ArtifactCommand::CreateSideChat { body, .. }) =
        command(apply(&mut state, toggle()))
    else {
        panic!("expected a new chat");
    };
    assert_eq!(body.anchor_kind.as_deref(), Some("general"));

    side_chat(&mut state, "c1");
    assert_eq!(apply(&mut state, toggle()), None);
    assert_eq!(state.side_chat_draft("doc"), Some("branch text"));
    apply(&mut state, DocumentAction::ViewBase(true));
    assert_eq!(state.side_chat_draft("doc"), None);
    apply(&mut state, toggle());
    assert!(state.shown_side_chat("doc").is_none());
}

#[test]
fn a_side_chat_message_takes_its_quotes_with_it() {
    let mut state = live("spec", None);
    side_chat(&mut state, "c1");
    apply(
        &mut state,
        DocumentAction::DiscussPassage {
            artifact_id: "doc".into(),
            text: "Ship on Monday.".into(),
            heading: Some("Notes".into()),
        },
    );
    let key = side_chat_target("c1").key();
    state
        .features
        .chats
        .drafts
        .insert(key.clone(), "later?".into());
    let send = || DocumentAction::SendSideChat {
        artifact_id: "doc".into(),
        chat_id: "c1".into(),
    };
    assert!(matches!(
        apply(&mut state, send()),
        Some(BackendEffect::Stream(_))
    ));
    assert!(!state.features.chats.drafts.contains_key(&key));
    let target = side_chat_target("c1");
    state.apply_stream_end(&target, Err(ApiError::local("offline")));
    assert_eq!(state.features.chats.drafts[&key], "later?");
    assert_eq!(state.features.artifacts.documents.quotes["c1"].len(), 1);

    apply(&mut state, send());
    state.apply_stream_event(&target, StreamEvent::UserMessage(Default::default()));
    assert!(!state.features.artifacts.documents.quotes.contains_key("c1"));
}

#[test]
fn side_chat_buttons_act_on_the_chat_named() {
    let ids = || ("doc".to_string(), "c1".to_string());
    let (artifact_id, chat_id) = ids();
    let cases = [
        (
            DocumentAction::ApplySideChat {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
            },
            ArtifactCommand::ApplySideChat {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
            },
        ),
        (
            DocumentAction::DiscardSideChat {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
            },
            ArtifactCommand::DiscardSideChat {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
            },
        ),
        (
            DocumentAction::SideChatToThread {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
            },
            ArtifactCommand::SendSideChatToThread {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
                note: None,
            },
        ),
        (
            DocumentAction::UndoEdit {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
                edit_id: "e1".into(),
                undone: true,
            },
            ArtifactCommand::UndoSideChatEdit {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
                edit_id: "e1".into(),
                undone: true,
            },
        ),
        (
            DocumentAction::SetSideChatModel {
                artifact_id: artifact_id.clone(),
                chat_id: chat_id.clone(),
                model: Some("sonnet".into()),
            },
            ArtifactCommand::SetSideChatModel {
                artifact_id,
                chat_id,
                body: PatchSideChatModelBody {
                    model_override: Some("sonnet".into()),
                },
            },
        ),
    ];
    for (action, expected) in cases {
        let mut state = live("spec", None);
        side_chat(&mut state, "c1");
        assert_eq!(command(apply(&mut state, action)), expected.into());
    }
}

#[test]
fn mermaid_prose_is_read_as_a_document() {
    assert!(is_markdown_document("# Flow\n\n```mermaid\ngraph TD\n```"));
    assert!(is_markdown_document("| a | b |\n|---|---|\n"));
    assert!(!is_markdown_document("graph TD\n  A-->B"));
    assert!(!is_markdown_document(
        "%% note\nsequenceDiagram\n  A->>B: hi"
    ));
    assert!(!is_markdown_document(
        "---\ntitle: x\n---\nflowchart LR\n# x"
    ));
    assert!(!is_markdown_document("grph TD\n  A-->B"));
    assert!(is_markdown_document("graphs explained\n\n## Why"));
}

#[test]
fn a_recording_filed_as_a_link_still_has_its_file_looked_up() {
    let mut state = live("url", Some("/srv/orchard/walkthrough.mp4"));
    apply(&mut state, DocumentAction::Load("doc".into()));
    let content = ApiCommand::Artifact(ArtifactCommand::Content {
        artifact_id: "doc".into(),
    });
    assert!(queued(&mut state).contains(&content));
}

#[test]
fn a_passage_holding_a_link_finds_its_heading() {
    let source = "# Plan\n\n## [Rollout](https://a.dev/r)\n\nRead the [runbook](https://a.dev/b) first.";
    let heading = nearest_heading(source, "Read the runbook first.");
    assert_eq!(heading.as_deref(), Some("Rollout"));
}

#[test]
fn showing_a_passage_reads_the_document_and_scrolls_to_it() {
    let mut state = AppState::empty_live("http://127.0.0.1:1", false);
    let show = DocumentAction::ShowPassage {
        artifact_id: "a1".into(),
        text: "Ten minutes per city.".into(),
        heading: Some("Cache".into()),
    };
    let Some(BackendEffect::Ui(roger_core::UiCommand::ScrollToText { region, texts })) =
        state.apply_document(show)
    else {
        panic!("nothing scrolls");
    };
    assert_eq!(region, "artifact-passage-a1");
    assert_eq!(texts, ["Ten minutes per city.", "Cache"]);
}
