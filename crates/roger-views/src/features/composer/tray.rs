use super::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, ComposerAction, CursorKind, Edges, FontWeight, IconKind, InspectorTab, LayerKind,
    NativeAction, Role, ShellAction, UiAction,
};
use roger_kit::{badge, label, paragraph, Tone};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::{AttachedContextItem, Attachment, OrchTaskStatus, StatusRefTone};
use roger_state::features::composer::{PendingAttachment, UploadState};
use roger_state::logic::integrations::linear_mentions::{
    preview_from_context_item, truncate_preview_text,
};
use roger_state::logic::threads::artifacts::group_artifact_versions;
use roger_state::logic::threads::thread_context::{extract_thread_preview, ThreadContextOptions};

fn group(name: &str, chips: impl Iterator<Item = Element>) -> Element {
    Element::container(Role::List)
        .with_label(name)
        .with_style(LayoutStyle::grid(2).gap(6.0))
        .children(chips)
}

fn chip(ctx: &RenderCtx<'_>, id: &str, icon: IconKind, title: &str, detail: &str) -> Element {
    let tokens = ctx.tokens;
    let mut chip = Element::row(Role::ListItem)
        .with_test_id(id)
        .with_label(title)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .min_w(0.0)
                .padding(Edges::new(2.0, 4.0, 2.0, 8.0))
                .gap(6.0)
                .align(Align::Center)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(Element::icon(icon, tokens.text_muted, 12.0))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .clip(),
                )
                .child(label(title, 11.5, FontWeight::Medium, tokens.text_primary))
                .child(label(detail, 11.0, FontWeight::Regular, tokens.text_muted)),
        );
    if ctx.is_hovered(id) {
        chip = chip.with_background(tokens.bg_surface_hover);
    }
    chip
}

fn opens(chip: Element, action: UiAction) -> Element {
    chip.with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
}

fn preview(ctx: &RenderCtx<'_>, anchor: &str, name: String, lines: Vec<Element>) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Tooltip)
        .with_test_id(format!("{anchor}-preview"))
        .with_label(name)
        .with_style(LayoutStyle::column().w(320.0).p(12.0).gap(6.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_layer(LayerSpec {
            kind: LayerKind::Tooltip,
            anchor: Some(roger_core::Anchor::Node(anchor.to_string())),
            placement: Placement {
                side: Side::Top,
                align: Align::Start,
                offset: 8.0,
            },
            dismiss: None,
            takes_focus: false,
            autofocus: None,
            inert: true,
        })
        .children(lines)
}

fn thread_preview(ctx: &RenderCtx<'_>, anchor: &str, item: &AttachedContextItem) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let task = state.task_by_id(&item.ref_id);
    let project = task
        .and_then(|task| task.project_id.as_deref())
        .and_then(|id| state.projects.iter().find(|p| p.id == id));
    let artifacts = state.artifacts.iter().filter(|a| a.task_id == item.ref_id);
    let pending = state
        .decisions
        .iter()
        .filter(|d| d.task_id == item.ref_id && d.status == "pending");
    let options = ThreadContextOptions {
        project_name: project.map(|project| project.name.as_str()),
        pending_decisions: task.map(|_| pending.count() as u64),
        artifact_count: task.map(|_| group_artifact_versions(artifacts).len() as u64),
        live_activity: task.and_then(|task| {
            let live = state.live_activity.get(&task.id);
            live.or(task.current_activity.as_ref()).map(String::as_str)
        }),
        ..Default::default()
    };
    let thread = extract_thread_preview(item, task, &options);

    let tone = match thread.status_tone {
        StatusRefTone::Live if thread.merge_queued => Tone::Accent,
        StatusRefTone::Live | StatusRefTone::Done => Tone::Success,
        StatusRefTone::Warn => Tone::Warning,
        StatusRefTone::Fail => Tone::Danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => Tone::Neutral,
    };
    let mut badges = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center))
        .child(badge(thread.status_label, tone, tokens));
    if thread.pending_decisions > 0 {
        let noun = if thread.pending_decisions == 1 {
            "decision"
        } else {
            "decisions"
        };
        let count = format!("{} {noun}", thread.pending_decisions);
        badges = badges.child(badge(count, Tone::Warning, tokens));
    }
    let small = |text: String| label(text, 11.0, FontWeight::Medium, tokens.text_muted);
    let mut lines = vec![badges, paragraph(&*thread.title, 12.5, tokens.text_primary, 1.35)];
    let place: Vec<String> = [thread.project_name, thread.branch]
        .into_iter()
        .flatten()
        .collect();
    if !place.is_empty() {
        lines.push(small(place.join(" · ")).ellipsis());
    }
    let failed = task.is_some_and(|task| task.status == OrchTaskStatus::Failed);
    let (body, color) = match (thread.error.filter(|_| failed), thread.live_activity) {
        (Some(error), _) => (error, tokens.danger),
        (None, live) => {
            let body = live
                .or(thread.latest_summary)
                .or(thread.goal)
                .unwrap_or_else(|| "No activity summary yet.".to_string());
            (body, tokens.text_secondary)
        }
    };
    lines.push(paragraph(body, 11.5, color, 1.4));
    lines.push(small(match thread.artifact_count {
        0 if thread.exists_live => "Click chip to inspect".to_string(),
        0 => "Thread removed".to_string(),
        1 => "1 artifact".to_string(),
        count => format!("{count} artifacts"),
    }));
    let name = format!("Thread {} preview", thread.title);
    preview(ctx, anchor, name, lines)
}

fn issue_preview_card(ctx: &RenderCtx<'_>, anchor: &str, item: &AttachedContextItem) -> Element {
    let tokens = ctx.tokens;
    let issue = preview_from_context_item(item);
    let description = if issue.description.is_empty() {
        "No description".to_string()
    } else {
        truncate_preview_text(&issue.description, 400).text
    };
    let lines = vec![
        label(
            [issue.code, issue.status]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            11.0,
            FontWeight::Medium,
            tokens.text_muted,
        ),
        paragraph(issue.title.clone(), 12.5, tokens.text_primary, 1.35),
        paragraph(description, 11.5, tokens.text_secondary, 1.4),
    ];
    preview(
        ctx,
        anchor,
        format!("Preview Linear issue {}", item.title),
        lines,
    )
}

fn context_chip(ctx: &RenderCtx<'_>, draft: &str, item: &AttachedContextItem) -> Element {
    let id = format!("context-{}", item.id);
    let icon = match item.kind.as_str() {
        "thread" => IconKind::Activity,
        "linear" => IconKind::Linear,
        "slack" | "side_chat" | "quote" => IconKind::MessageSquare,
        "diff" => IconKind::GitBranch,
        _ => IconKind::FileText,
    };
    let thread = item.kind == "thread";
    let remove = ComposerAction::RemoveContext {
        draft: draft.to_string(),
        id: item.id.clone(),
    };
    let remove_name = if thread {
        format!("Remove thread context {}", item.title)
    } else {
        format!("Remove context {}", item.title)
    };
    let remove = icon_button(
        ctx,
        &format!("{id}-remove"),
        &remove_name,
        IconKind::X,
        20.0,
        remove.into(),
    );
    let mut body = chip(ctx, &id, icon, &item.title, &item.subtitle).child(remove);
    if thread {
        let open = UiAction::OpenInspector {
            task_id: item.ref_id.clone(),
            tab: InspectorTab::Activity,
        };
        body = opens(body, open).with_label(format!("Inspect thread {}", item.title));
    } else if let Some(url) = item.url.clone() {
        body = opens(body, UiAction::Native(NativeAction::OpenExternal(url)));
    }
    match hover_preview(ctx, &id, item) {
        Some(card) => body.child(card),
        None => body,
    }
}

pub fn hover_preview(
    ctx: &RenderCtx<'_>,
    anchor: &str,
    item: &AttachedContextItem,
) -> Option<Element> {
    if !ctx.ui.previews(anchor) {
        return None;
    }
    match item.kind.as_str() {
        "thread" => Some(thread_preview(ctx, anchor, item)),
        "linear" => Some(issue_preview_card(ctx, anchor, item)),
        _ => None,
    }
}

fn file_chip(
    ctx: &RenderCtx<'_>,
    draft: &str,
    file: &PendingAttachment,
    images: &[Attachment],
) -> Element {
    let id = format!("attachment-{}", file.key);
    let (icon, detail) = match &file.state {
        UploadState::Uploading => (IconKind::Paperclip, "Uploading…".to_string()),
        UploadState::Failed(error) => (IconKind::AlertTriangle, format!("Upload failed: {error}")),
        UploadState::Ready(_) => (IconKind::Paperclip, String::new()),
    };
    let mut body = chip(ctx, &id, icon, &file.name, &detail);
    if let UploadState::Ready(ready) = &file.state {
        if let Some(index) = images.iter().position(|image| image.id == ready.id) {
            let open = ShellAction::OpenLightbox {
                images: images.to_vec(),
                index,
            };
            body = opens(body, open.into()).with_label(format!("Open {}", file.name));
        }
    }
    if matches!(file.state, UploadState::Failed(_)) {
        let retry = ComposerAction::RetryUpload {
            draft: draft.to_string(),
            key: file.key.clone(),
        };
        body = body.child(icon_button(
            ctx,
            &format!("{id}-retry"),
            &format!("Retry uploading {}", file.name),
            IconKind::Refresh,
            20.0,
            retry.into(),
        ));
    }
    let remove = ComposerAction::RemoveAttachment {
        draft: draft.to_string(),
        key: file.key.clone(),
    };
    body.child(icon_button(
        ctx,
        &format!("{id}-remove"),
        &format!("Remove {}", file.name),
        IconKind::X,
        20.0,
        remove.into(),
    ))
}

pub fn tray(ctx: &RenderCtx<'_>, draft: &str) -> Option<Element> {
    let extras = ctx.state.features.composer.extras.get(draft)?;
    if extras.attachments.is_empty() && extras.context.is_empty() {
        return None;
    }
    let mut tray = Element::column(Role::Region)
        .with_test_id(format!("tray-{draft}"))
        .with_style(LayoutStyle::column().gap(6.0).px(4.0));
    if !extras.context.is_empty() {
        let chips = extras.context.iter().map(|i| context_chip(ctx, draft, i));
        tray = tray.child(group("Attached context items", chips));
    }
    if !extras.attachments.is_empty() {
        let images: Vec<Attachment> = extras
            .attachments
            .iter()
            .filter_map(|file| match &file.state {
                UploadState::Ready(ready) if ready.is_image => Some(ready.clone()),
                _ => None,
            })
            .collect();
        let chips = extras.attachments.iter();
        let chips = chips.map(|file| file_chip(ctx, draft, file, &images));
        tray = tray.child(group("Pending attachments", chips));
    }
    Some(tray)
}
