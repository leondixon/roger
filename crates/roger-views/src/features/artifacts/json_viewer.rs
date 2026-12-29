use super::{editing, lines, selection};
use crate::features::widgets::{empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{DocumentAction, Edges, FileCopy, FilesAction, IconKind, Role, UiAction};
use roger_kit::{badge, virtual_list, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::features::files::FILE_LINES;
use roger_state::logic::integrations::file_viewer::{JsonView, JsonlRecord};
use roger_text::highlight::Language;

struct JsonTarget<'a> {
    name: &'a str,
    prefix: &'a str,
    list_id: String,
    row_prefix: &'a str,
    records_id: String,
    record_prefix: &'a str,
    copy_formatted_id: &'a str,
    copy_formatted_key: String,
    copy_formatted_action: UiAction,
    copy_record_key: &'a dyn Fn(usize) -> String,
    copy_record_action: &'a dyn Fn(usize) -> UiAction,
    truncated_notice: &'a dyn Fn(usize) -> String,
    selection_region: Option<String>,
}

pub fn build_file(ctx: &RenderCtx<'_>, name: &str, json: &JsonView) -> Element {
    let record_key = |line: usize| format!("file-record-{line}");
    let record_action = |line: usize| FilesAction::Copy(FileCopy::Record(line)).into();
    let truncated = |count: usize| {
        format!(
            "Showing first {count} records. Switch to Source or Download for the full file."
        )
    };
    build(
        ctx,
        json,
        &JsonTarget {
            name,
            prefix: "file-json",
            list_id: FILE_LINES.to_string(),
            row_prefix: "file-line",
            records_id: "file-records".to_string(),
            record_prefix: "file-record",
            copy_formatted_id: "file-copy-formatted",
            copy_formatted_key: "file-formatted".to_string(),
            copy_formatted_action: FilesAction::Copy(FileCopy::FormattedJson).into(),
            copy_record_key: &record_key,
            copy_record_action: &record_action,
            truncated_notice: &truncated,
            selection_region: None,
        },
    )
}

pub fn build_artifact(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, json: &JsonView) -> Element {
    let id = artifact.id.clone();
    let record_key = |line: usize| format!("artifact-record-{id}-{line}");
    let record_action = |line: usize| {
        editing::action(DocumentAction::CopyFormatted {
            artifact_id: id.clone(),
            record_line: Some(line),
        })
    };
    let truncated =
        |count: usize| format!("Showing first {count} records. Switch to Source for the full file.");
    build(
        ctx,
        json,
        &JsonTarget {
            name: &artifact.title,
            prefix: "artifact-json",
            list_id: format!("artifact-json:{}", artifact.id),
            row_prefix: "artifact-json-line",
            records_id: format!("artifact-json-records:{}", artifact.id),
            record_prefix: "artifact-json-record",
            copy_formatted_id: "artifact-copy-formatted",
            copy_formatted_key: format!("artifact-formatted-{}", artifact.id),
            copy_formatted_action: editing::action(DocumentAction::CopyFormatted {
                artifact_id: artifact.id.clone(),
                record_line: None,
            }),
            copy_record_key: &record_key,
            copy_record_action: &record_action,
            truncated_notice: &truncated,
            selection_region: Some(selection::region(artifact)),
        },
    )
}

fn bar() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_w(0.0)
            .shrink(0.0)
            .padding(Edges::new(12.0, 16.0, 12.0, 20.0))
            .gap(12.0)
            .align(Align::Center),
    )
}

fn fill() -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
}

fn note(ctx: &RenderCtx<'_>, test_id: String, text: String) -> Element {
    let tokens = ctx.tokens;
    bar()
        .with_test_id(test_id)
        .with_label(text.clone())
        .child(text_line(text, tokens.size_xs, tokens.text_muted))
}

fn copy_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    name: &str,
    key: &str,
    action: UiAction,
) -> Element {
    let copied = ctx.state.is_copied(key);
    small_button(
        ctx,
        test_id,
        if copied { "Copied" } else { text },
        ButtonVariant::Ghost,
        Some(if copied {
            IconKind::Check
        } else {
            IconKind::Copy
        }),
        action,
    )
    .with_label(name)
}

fn build(ctx: &RenderCtx<'_>, json: &JsonView, target: &JsonTarget<'_>) -> Element {
    let tokens = ctx.tokens;
    let (summary, error) = match json {
        JsonView::Document { summary, error, .. } => (summary, error.as_deref()),
        JsonView::Lines { summary, .. } => (summary, None),
    };
    let mut controls = bar().child(
        badge(summary.clone(), Tone::Muted, tokens)
            .with_test_id(format!("{}-summary", target.prefix))
            .with_label(summary.clone()),
    );
    if let Some(error) = error {
        controls = controls
            .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 12.0))
            .child(
                text_line(error, tokens.size_xs, tokens.danger)
                    .with_test_id(format!("{}-error", target.prefix))
                    .with_tooltip(error)
                    .ellipsis(),
            );
    }
    controls = controls.child(roger_kit::spacer());
    if matches!(json, JsonView::Document { error: None, .. }) {
        controls = controls.child(copy_button(
            ctx,
            target.copy_formatted_id,
            "Copy formatted",
            "Copy formatted",
            &target.copy_formatted_key,
            target.copy_formatted_action.clone(),
        ));
    }
    let language = Language::from_fence("json");
    let view = fill().child(controls);
    match json {
        JsonView::Document { formatted, .. } => {
            let mut list = lines::list_text(
                ctx,
                lines::Code {
                    list: &target.list_id,
                    row: target.row_prefix,
                    label: format!("Formatted JSON of {}", target.name),
                    numbered: true,
                    language,
                    marked: None,
                },
                formatted,
            );
            if let Some(region) = &target.selection_region {
                list = list.selection_region(region.clone());
            }
            view.child(list)
        }
        JsonView::Lines {
            records,
            is_truncated,
            ..
        } => {
            let mut view = view;
            if *is_truncated {
                view = view.child(note(
                    ctx,
                    format!("{}-truncated", target.prefix),
                    (target.truncated_notice)(records.len()),
                ));
            }
            if records.is_empty() {
                return view.child(empty_state(
                    ctx,
                    &format!("{}-empty", target.prefix),
                    "No JSON records found.",
                    "",
                    Vec::new(),
                ));
            }
            let mut list = virtual_list(
                ctx.ui,
                &target.records_id,
                records.len(),
                96.0,
                tokens,
                |index| record_row(ctx, &records[index], language, target),
            );
            list.style.flex_grow = 1.0;
            let region = target
                .selection_region
                .clone()
                .unwrap_or_else(|| target.records_id.clone());
            view.child(list.selection_region(region))
        }
    }
}

fn record_row(
    ctx: &RenderCtx<'_>,
    record: &JsonlRecord,
    language: Option<Language>,
    target: &JsonTarget<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let number = record.line;
    let mut head = bar().child(badge(format!("Line {number}"), Tone::Muted, tokens));
    if let Some(error) = &record.error {
        head = head.child(text_line(error, tokens.size_xs, tokens.danger).ellipsis());
    }
    let key = (target.copy_record_key)(number);
    head = head.child(roger_kit::spacer()).child(copy_button(
        ctx,
        &format!("{}-copy-{number}", target.record_prefix),
        "Copy",
        &format!("Copy record on line {number}"),
        &key,
        (target.copy_record_action)(number),
    ));
    let region = format!("{}-{number}", target.record_prefix);
    let code = lines::Code {
        list: &region,
        row: &region,
        label: String::new(),
        language,
        marked: None,
        numbered: false,
    };
    let body = record.formatted.split('\n').enumerate();
    Element::column(Role::ListItem)
        .with_test_id(format!("{}-{number}", target.record_prefix))
        .with_label(format!("Line {number}"))
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(head)
        .children(body.map(|(index, line)| lines::line(ctx, &code, index, line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::artifacts::{document, files};
    use roger_core::{ArtifactsAction, DocMode, InspectorAction, Size};
    use roger_kit::Interaction;
    use roger_protocol::{
        ApiCommand, ApiResponse, OrchTask, ReviewCommand, ReviewReply, TaskFileResponse,
    };
    use roger_state::AppState;
    use roger_tokens::TokenBundle;

    fn count_by_prefix(el: &Element, prefix: &str) -> usize {
        let own = usize::from(
            el.test_id
                .as_deref()
                .is_some_and(|id| id.starts_with(prefix)),
        );
        own + el
            .children
            .iter()
            .map(|c| count_by_prefix(c, prefix))
            .sum::<usize>()
    }

    fn find_by_id<'a>(el: &'a Element, id: &str) -> Option<&'a Element> {
        if el.test_id.as_deref() == Some(id) {
            return Some(el);
        }
        el.children.iter().find_map(|c| find_by_id(c, id))
    }

    fn ctx<'a>(
        state: &'a AppState,
        tokens: &'a roger_core::ResolvedTokens,
        ui: &'a Interaction,
    ) -> RenderCtx<'a> {
        RenderCtx {
            state,
            tokens,
            viewport: Size::new(1440.0, 900.0),
            time_sec: 0.0,
            ui,
            focused_test_id: None,
            hovered_test_id: None,
            hot_reload_generation: 0,
            measurer: None,
            precomputed_dock: None,
            cached_deck_cards: std::cell::OnceCell::new(),
        }
    }

    #[test]
    fn large_json_and_jsonl_thread_files_use_virtual_rows() {
        let mut big = String::from("{");
        for i in 0..3_000 {
            if i > 0 {
                big.push(',');
            }
            big.push_str(&format!("\"k{i}\":{i}"));
        }
        big.push('}');

        let mut state = AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.apply_action(
            InspectorAction::OpenFile {
                task_id: Some("t1".into()),
                chat_id: None,
                path: "big.json".into(),
                line: None,
                line_end: None,
            }
            .into(),
        );
        let cmd: ApiCommand = ReviewCommand::ReadFile {
            task_id: "t1".into(),
            path: "big.json".into(),
        }
        .into();
        state.apply_response(
            &cmd,
            ApiResponse::Review(ReviewReply::ReadFile(Box::new(TaskFileResponse {
                path: "big.json".into(),
                display_path: "big.json".into(),
                content: Some(big),
                ..Default::default()
            }))),
        );
        let tokens = TokenBundle::default().resolve(state.theme, state.accent, 0);
        let ui = Interaction::default();
        let open = state.features.inspector.open_file.as_ref().unwrap();
        let root = files::build(&ctx(&state, &tokens, &ui), None, open);
        let built = count_by_prefix(&root, "file-line-");
        assert!(built > 0 && built < 100, "expected virtual rows, got {built}");
        assert_eq!(
            find_by_id(&root, "file-mode-formatted").map(|n| n.selected),
            Some(true)
        );

        let mut jsonl = String::new();
        for i in 0..600 {
            jsonl.push_str(&format!("{{\"idx\":{i},\"ok\":true}}\n"));
        }
        state.apply_action(
            InspectorAction::OpenFile {
                task_id: Some("t1".into()),
                chat_id: None,
                path: "stream.jsonl".into(),
                line: None,
                line_end: None,
            }
            .into(),
        );
        let cmd: ApiCommand = ReviewCommand::ReadFile {
            task_id: "t1".into(),
            path: "stream.jsonl".into(),
        }
        .into();
        state.apply_response(
            &cmd,
            ApiResponse::Review(ReviewReply::ReadFile(Box::new(TaskFileResponse {
                path: "stream.jsonl".into(),
                display_path: "stream.jsonl".into(),
                content: Some(jsonl),
                ..Default::default()
            }))),
        );
        let open = state.features.inspector.open_file.as_ref().unwrap();
        let root = files::build(&ctx(&state, &tokens, &ui), None, open);
        let built_records = count_by_prefix(&root, "file-record-");
        assert!(
            built_records > 0 && built_records < 80,
            "expected virtual JSONL records, got {built_records}"
        );
    }

    #[test]
    fn json_artifact_defaults_to_formatted_when_valid_and_source_when_invalid() {
        let task = OrchTask {
            id: "t1".into(),
            title: "Task".into(),
            ..Default::default()
        };
        let valid = OrchArtifact {
            id: "a_valid".into(),
            task_id: "t1".into(),
            kind: "doc".into(),
            title: "settings.jsonc".into(),
            content: Some("{ // comment\n  \"port\": 8080,\n}".into()),
            ..Default::default()
        };
        let broken = OrchArtifact {
            id: "a_broken".into(),
            task_id: "t1".into(),
            kind: "doc".into(),
            title: "broken.json".into(),
            content: Some("{not valid".into()),
            ..Default::default()
        };
        let mut state = AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.tasks = vec![task.clone()];
        state.artifacts = vec![valid.clone(), broken.clone()];
        state.apply_action(ArtifactsAction::Open("a_valid".into()).into());
        let tokens = TokenBundle::default().resolve(state.theme, state.accent, 0);
        let ui = Interaction::default();

        let root = document::build(&ctx(&state, &tokens, &ui), &task, &valid);
        assert!(find_by_id(&root, "artifact-json-summary").is_some());
        assert_eq!(
            find_by_id(&root, "artifact-mode-read").map(|n| n.selected),
            Some(true)
        );
        assert!(find_by_id(&root, "artifact-mode-split").is_none());

        state.apply_action(
            ArtifactsAction::Document(DocumentAction::SetMode {
                artifact_id: "a_valid".into(),
                mode: DocMode::Source,
            })
            .into(),
        );
        let root = document::build(&ctx(&state, &tokens, &ui), &task, &valid);
        assert!(find_by_id(&root, "artifact-json-summary").is_none());
        assert_eq!(
            find_by_id(&root, "artifact-mode-source").map(|n| n.selected),
            Some(true)
        );

        state.apply_action(ArtifactsAction::Open("a_broken".into()).into());
        let root = document::build(&ctx(&state, &tokens, &ui), &task, &broken);
        assert!(find_by_id(&root, "artifact-json-summary").is_none());
        assert_eq!(
            find_by_id(&root, "artifact-mode-source").map(|n| n.selected),
            Some(true)
        );

        state.apply_action(
            ArtifactsAction::Document(DocumentAction::SetMode {
                artifact_id: "a_broken".into(),
                mode: DocMode::Read,
            })
            .into(),
        );
        let root = document::build(&ctx(&state, &tokens, &ui), &task, &broken);
        assert!(find_by_id(&root, "artifact-json-error").is_some());
        assert_eq!(
            find_by_id(&root, "artifact-mode-read").map(|n| n.selected),
            Some(true)
        );
    }
}
