use super::icon_button;
use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, ComposerAction, CursorKind, DocumentsAction, Edges, FontKind, FontWeight,
    IconKind, InspectorTab, LayerKind, NativeAction, PixelSpriteKind, Role, Shadow, ShellAction,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::rich::MarkdownView;
use roger_kit::{
    divider, label, mono_line, paragraph, preview_enter, quiet_scroll_area, spacer, tone_colors,
    Tone,
};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::{AttachedContextItem, Attachment, OrchTaskStatus, StatusRefTone};
use roger_state::features::composer::{PendingAttachment, UploadState};
use roger_state::logic::integrations::linear_mentions::preview_from_context_item;
use roger_state::logic::threads::artifacts::group_artifact_versions;
use roger_state::logic::threads::thread_context::{extract_thread_preview, ThreadContextOptions};
use roger_state::logic::threads::ticket_status::{
    linear_ticket_status, original_status_name, ticket_status_label,
};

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

fn preview_shell(
    ctx: &RenderCtx<'_>,
    anchor: &str,
    name: String,
    border: Option<Border>,
    max_height: Option<f32>,
    lines: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("{anchor}-preview");
    let mut style = LayoutStyle::column()
        .w(320.0)
        .padding(Edges::xy(12.0, 10.0))
        .gap(7.0);
    if let Some(max_h) = max_height {
        style = style.max_h(max_h).clip();
    }
    let mut panel = Element::column(Role::Dialog)
        .with_test_id(id.clone())
        .with_label(name)
        .with_style(style)
        .with_background(tokens.bg_elevated)
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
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
            inert: false,
        })
        .children(lines);
    if let Some(border) = border {
        panel = panel.with_border(border);
    }
    preview_enter(ctx.ui, &id, panel)
}

fn pill_badge(text: &str, icon: Option<IconKind>, tone: Tone, outline: bool, tokens: &roger_core::ResolvedTokens) -> Element {
    let (bg, border, fg) = tone_colors(tone, tokens);
    let mut el = Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(16.0)
                .px(6.0)
                .gap(3.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if outline { Color::TRANSPARENT } else { bg })
        .with_border(Border::new(
            1.0,
            if outline { border } else { Color::TRANSPARENT },
        ))
        .with_radius(999.0);
    if let Some(icon) = icon {
        el = el.child(Element::icon(icon, fg, 9.0));
    }
    el.child(label(text, 10.0, FontWeight::Medium, fg))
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
    let crew_identity = task.and_then(|t| {
        let threads = state.dock_threads();
        state.crew_identities(&threads).get(&t.id).copied()
    });
    let options = ThreadContextOptions {
        project_name: project.map(|project| project.name.as_str()),
        crew_identity,
        pending_decisions: task.map(|_| pending.count() as u64),
        artifact_count: task.map(|_| group_artifact_versions(artifacts).len() as u64),
        live_activity: task.and_then(|task| {
            let live = state.live_activity.get(&task.id);
            live.or(task.current_activity.as_ref()).map(String::as_str)
        }),
    };
    let thread = extract_thread_preview(item, task, &options);
    let accent = Color::parse_css(&thread.accent).unwrap_or(tokens.accent_text);

    let tone = match thread.status_tone {
        StatusRefTone::Live if thread.merge_queued => Tone::Accent,
        StatusRefTone::Live | StatusRefTone::Done => Tone::Success,
        StatusRefTone::Warn => Tone::Warning,
        StatusRefTone::Fail => Tone::Danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => Tone::Neutral,
    };

    let mut meta = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Center));
    if let (Some(bot), Some(palette)) = (thread.bot, thread.palette) {
        meta = meta.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(22.0)
                        .h(22.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(Color::from_rgba8(0x15, 0x16, 0x19, 0xff))
                .with_border(Border::new(1.0, accent.with_alpha(0.72)))
                .with_radius(11.0)
                .child(Element::pixel_art(
                    PixelSpriteKind::CrewSprite {
                        bot: bot as u8,
                        palette: palette as u8,
                        face: crate::features::dock::robot_face_for_task(
                            thread.status,
                            false,
                            false,
                        ),
                        tick: crate::features::dock::robot_tick(ctx),
                        calm: false,
                        centered: true,
                        reduced: ctx.ui.motion.reduced,
                    },
                    16.0,
                )),
        );
    } else {
        meta = meta.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(accent)
                .with_radius(3.5),
        );
    }
    meta = meta.child(pill_badge(
        thread.status_label,
        thread.merge_queued.then_some(IconKind::GitMerge),
        tone,
        false,
        tokens,
    ));
    if let Some(bot) = thread.bot {
        meta = meta.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(5.0, 1.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(accent.with_alpha(0.14))
                .with_border(Border::new(1.0, accent.with_alpha(0.52)))
                .with_radius(3.0)
                .child(Element::text(
                    bot.name().to_uppercase(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 9.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: accent,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    }
    if thread.pending_decisions > 0 {
        let noun = if thread.pending_decisions == 1 {
            "decision"
        } else {
            "decisions"
        };
        let count = format!("{} {noun}", thread.pending_decisions);
        meta = meta.child(pill_badge(
            &count,
            Some(IconKind::AlertTriangle),
            Tone::Warning,
            true,
            tokens,
        ));
    }

    let title = Element::text(
        thread.title.clone(),
        TextStyle {
            font: FontKind::Sans,
            size: 13.0,
            weight: FontWeight::SemiBold,
            line_height: 1.35,
            color: tokens.text_strong,
            align: TextAlign::Left,
            wrap: true,
        },
    )
    .with_style(LayoutStyle::default().w_full());

    let mut lines = vec![meta, title];

    if thread.project_name.is_some() || thread.branch.is_some() {
        let repo_chip = thread.project_name.as_ref().map(|name| {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).min_w(0.0))
                .child(Element::icon(IconKind::FolderGit2, tokens.text_secondary, 11.0))
                .child(label(name.as_str(), 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis())
        });
        let branch_chip = thread.branch.as_ref().map(|branch| {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).min_w(0.0))
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                .child(mono_line(branch.as_str(), 10.5, tokens.text_muted).ellipsis())
        });
        let combined_len = thread.project_name.as_ref().map_or(0, String::len)
            + thread.branch.as_ref().map_or(0, String::len);
        if combined_len > 38 && repo_chip.is_some() && branch_chip.is_some() {
            lines.push(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(4.0).min_w(0.0))
                    .children(repo_chip)
                    .children(branch_chip),
            );
        } else {
            lines.push(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center).min_w(0.0))
                    .children(repo_chip)
                    .children(branch_chip),
            );
        }
    }

    let shows_activity = thread.status.is_live()
        || matches!(
            thread.status,
            OrchTaskStatus::Queued | OrchTaskStatus::ReadyToShip
        );
    let (is_live, body_text, body_color) = if shows_activity && thread.live_activity.is_some() {
        (true, thread.live_activity.unwrap_or_default(), tokens.text_primary)
    } else if thread.status == OrchTaskStatus::Failed && thread.error.is_some() {
        (false, thread.error.unwrap_or_default(), tokens.danger)
    } else if let Some(summary) = thread.latest_summary {
        (false, summary, tokens.text_secondary)
    } else if let Some(live) = thread.live_activity {
        (true, live, tokens.text_primary)
    } else if let Some(goal) = thread.goal {
        (false, goal, tokens.text_secondary)
    } else {
        (false, "No activity summary yet.".to_string(), tokens.text_muted)
    };
    let mut body_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Start));
    if is_live {
        body_row = body_row.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .w(6.0)
                        .h(6.0)
                        .margin(Edges::new(6.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .with_background(accent)
                .with_radius(3.0),
        );
    }
    body_row = body_row.child(
        paragraph(body_text, 12.0, body_color, 1.45)
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
    );
    lines.push(body_row);

    let left_foot = if thread.artifact_count > 0 {
        let noun = if thread.artifact_count == 1 {
            "artifact"
        } else {
            "artifacts"
        };
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(4.0).align(Align::Center))
            .child(Element::icon(IconKind::FileText, tokens.text_muted, 10.0))
            .child(label(
                format!("{} {noun}", thread.artifact_count),
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            ))
    } else {
        label(
            if thread.exists_live {
                "Click chip to inspect"
            } else {
                "Thread removed"
            },
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        )
    };
    let mut foot_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(6.0, 0.0, 0.0, 0.0))
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .child(left_foot)
        .child(spacer());
    if thread.exists_live && !thread.task_id.is_empty() {
        let inspect_id = format!("{anchor}-inspect");
        let hovered = ctx.is_hovered(&inspect_id);
        foot_row = foot_row.child(
            Element::row(Role::Button)
                .with_test_id(inspect_id)
                .with_label(format!("Inspect {}", thread.title))
                .with_action(UiAction::OpenInspector {
                    task_id: thread.task_id.clone(),
                    tab: InspectorTab::Activity,
                })
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .gap(3.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_radius(6.0)
                .child(label("Inspect", 11.0, FontWeight::Medium, tokens.accent_text))
                .child(Element::icon(IconKind::ArrowUpRight, tokens.accent_text, 11.0)),
        );
    }
    lines.push(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full())
            .child(divider(tokens))
            .child(foot_row),
    );

    let name = format!("Thread {} preview", thread.title);
    preview_shell(
        ctx,
        anchor,
        name,
        Some(Border::new(1.0, tokens.border_subtle)),
        None,
        lines,
    )
}

fn issue_preview_card(ctx: &RenderCtx<'_>, anchor: &str, item: &AttachedContextItem) -> Element {
    let tokens = ctx.tokens;
    let issue = preview_from_context_item(item);
    let mut meta = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Center))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                .child(Element::icon(IconKind::Ticket, tokens.accent_text, 11.0))
                .child(Element::text(
                    issue.code.clone(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.25,
                        color: tokens.accent_text,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    if !issue.status.is_empty() {
        let status = linear_ticket_status(issue.status_type.as_deref(), &issue.status);
        let color = status_color(status, tokens);
        meta = meta.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .h(16.0)
                        .px(5.0)
                        .gap(4.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(color.with_alpha(0.14))
                .with_radius(999.0)
                .child(Element::icon(status_icon(status), color, 10.0))
                .child(label(
                    ticket_status_label(status, &issue.status),
                    10.5,
                    FontWeight::Medium,
                    color,
                )),
        );
        if let Some(original) = original_status_name(status, &issue.status) {
            meta = meta.child(label(original, 11.0, FontWeight::Regular, tokens.text_muted));
        }
    }
    if !issue.priority.is_empty() {
        let lower = issue.priority.to_ascii_lowercase();
        let tone = if lower.contains("urgent") || lower.contains("high") {
            Tone::Warning
        } else {
            Tone::Neutral
        };
        meta = meta.child(pill_badge(&issue.priority, None, tone, true, tokens));
    }

    let title = Element::text(
        issue.title.clone(),
        TextStyle {
            font: FontKind::Sans,
            size: 13.0,
            weight: FontWeight::SemiBold,
            line_height: 1.35,
            color: tokens.text_strong,
            align: TextAlign::Left,
            wrap: true,
        },
    )
    .with_style(LayoutStyle::default().w_full());

    let mut lines = vec![meta, title];

    if issue.description.is_empty() {
        lines.push(label(
            "No description",
            12.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    } else {
        let key = format!("linear-preview:{anchor}");
        let view = ctx.state.features.documents.view(&key);
        let document = key.clone();
        let events = move |event| {
            Some(
                DocumentsAction::Event {
                    document: document.clone(),
                    task_id: None,
                    event,
                }
                .into(),
            )
        };
        let mut markdown = MarkdownView::new(&key);
        markdown.size = 12.0;
        markdown.line_height = 1.45;
        markdown.gap = 5.0;
        markdown.events = Some(&events);
        markdown.state = Some(&view);
        lines.push(
            quiet_scroll_area(ctx.ui, &format!("{anchor}-desc-scroll"), tokens)
                .with_style(LayoutStyle::column().w_full().max_h(260.0).min_h(0.0).clip())
                .child(markdown.view(&issue.description, tokens)),
        );
    }

    let visible_labels: Vec<&String> = issue.labels.iter().take(3).collect();
    let extra_labels = issue.labels.len().saturating_sub(visible_labels.len());
    let url = issue.url.clone().filter(|u| !u.is_empty());
    let has_footer = !issue.assignee.is_empty() || !visible_labels.is_empty() || url.is_some();
    if has_footer {
        let mut foot = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(4.0, 0.0, 0.0, 0.0))
                .gap(6.0)
                .align(Align::Center),
        );
        if !issue.assignee.is_empty() {
            foot = foot.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(3.0).align(Align::Center).min_w(0.0))
                    .child(Element::icon(IconKind::User, tokens.text_muted, 10.0))
                    .child(label(&issue.assignee, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis()),
            );
        }
        for name in visible_labels {
            foot = foot.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(3.0).align(Align::Center).min_w(0.0))
                    .child(Element::icon(IconKind::Tag, tokens.text_muted, 10.0))
                    .child(label(name, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis()),
            );
        }
        if extra_labels > 0 {
            foot = foot.child(label(
                format!("+{extra_labels}"),
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        foot = foot.child(spacer());
        if let Some(url) = url {
            let open_id = format!("{anchor}-open");
            let hovered = ctx.is_hovered(&open_id);
            foot = foot.child(
                Element::row(Role::Button)
                    .with_test_id(open_id)
                    .with_label(format!("Open {} in Linear", issue.code))
                    .with_action(UiAction::Native(NativeAction::OpenExternal(url)))
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(6.0, 2.0))
                            .gap(3.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if hovered {
                        tokens.bg_surface_hover
                    } else {
                        tokens.bg_surface
                    })
                    .with_radius(6.0)
                    .child(Element::icon(IconKind::ExternalLink, tokens.accent_text, 10.0))
                    .child(label("Open", 11.0, FontWeight::Medium, tokens.accent_text)),
            );
        }
        lines.push(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full())
                .child(divider(tokens))
                .child(foot),
        );
    }

    preview_shell(
        ctx,
        anchor,
        format!("Preview Linear issue {}: {}", issue.code, issue.title),
        None,
        Some((ctx.viewport.height - 16.0).min(480.0)),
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
