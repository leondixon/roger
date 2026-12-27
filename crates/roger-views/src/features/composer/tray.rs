use crate::features::dock::diagonal_hatch;
use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, ComposerAction, CursorKind, DocumentsAction, Ease, Edges, FontKind, FontWeight,
    IconKind, InspectorTab, LayerKind, NativeAction, ObjectFit, PixelSpriteKind, Role, Shadow,
    ShellAction, Size, TextAlign, TextStyle, UiAction,
};
use roger_kit::rich::MarkdownView;
use roger_kit::{
    divider, label, mono_line, paragraph, preview_enter, quiet_scroll_area, spacer, tone_colors,
    Tone,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::{AttachedContextItem, Attachment, OrchTaskStatus, StatusRefTone};
use roger_state::features::composer::{PendingAttachment, UploadState};
use roger_state::logic::integrations::linear_mentions::preview_from_context_item;
use roger_state::logic::threads::artifacts::group_artifact_versions;
use roger_state::logic::threads::thread_context::{
    extract_thread_preview, ThreadContextOptions, ThreadPreview,
};
use roger_state::logic::threads::ticket_status::{
    linear_ticket_status, original_status_name, ticket_status_label,
};

fn blend(base: Color, top: Color, alpha: f32) -> Color {
    let inv = 1.0 - alpha;
    Color::rgba(
        base.r * inv + top.r * alpha,
        base.g * inv + top.g * alpha,
        base.b * inv + top.b * alpha,
        1.0,
    )
}

fn pulse_alpha(ctx: &RenderCtx<'_>) -> f32 {
    if ctx.ui.motion.reduced {
        return 1.0;
    }
    let phase = (ctx.wall_time_sec() / 1.8) * std::f32::consts::TAU;
    0.675 + 0.325 * phase.cos()
}

fn chip_strip(name: &str, items: Vec<(Element, f32)>) -> Element {
    const MAX_ROW_WIDTH: f32 = 540.0;
    let mut rows: Vec<Vec<Element>> = Vec::new();
    let mut current: Vec<Element> = Vec::new();
    let mut row_w = 0.0_f32;
    for (el, est_w) in items {
        let gap = if current.is_empty() { 0.0 } else { 6.0 };
        if !current.is_empty() && row_w + gap + est_w > MAX_ROW_WIDTH {
            rows.push(std::mem::take(&mut current));
            row_w = 0.0;
        }
        row_w += if current.is_empty() { est_w } else { 6.0 + est_w };
        current.push(el);
    }
    if !current.is_empty() {
        rows.push(current);
    }
    if rows.len() == 1 {
        let row = rows.pop().unwrap_or_default();
        return Element::row(Role::List)
            .with_label(name)
            .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
            .children(row);
    }
    Element::column(Role::List)
        .with_label(name)
        .with_style(LayoutStyle::column().w_full().gap(6.0))
        .children(rows.into_iter().map(|row| {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .children(row)
        }))
}

fn chip_remove_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    idle_color: Color,
    hover_color: Color,
    action: UiAction,
) -> Element {
    let hovered = ctx.is_hovered(id) || ctx.is_focused(id);
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(12.0)
                .h(12.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(
            IconKind::X,
            if hovered { hover_color } else { idle_color },
            12.0,
        ))
}

fn thread_corner_brackets(accent: Color) -> [Element; 4] {
    let bar = |inset: AbsoluteInset, w: f32, h: f32| {
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().pos_absolute(inset).w(w).h(h))
            .with_background(accent)
    };
    [
        bar(AbsoluteInset::tl(0.0, 0.0), 5.0, 1.5),
        bar(AbsoluteInset::tl(0.0, 0.0), 1.5, 5.0),
        bar(AbsoluteInset::br(0.0, 0.0), 5.0, 1.5),
        bar(AbsoluteInset::br(0.0, 0.0), 1.5, 5.0),
    ]
}

fn resolve_thread_preview(ctx: &RenderCtx<'_>, item: &AttachedContextItem) -> ThreadPreview {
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
    extract_thread_preview(item, task, &options)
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

fn pill_badge(
    text: &str,
    icon: Option<IconKind>,
    tone: Tone,
    outline: bool,
    pill: bool,
    tokens: &roger_core::ResolvedTokens,
) -> Element {
    let (bg, border, fg) = tone_colors(tone, tokens);
    let mut el = Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(16.0)
                .px(5.0)
                .gap(3.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(if pill { 999.0 } else { 4.0 });
    if outline {
        el = el.with_border(Border::new(1.0, border));
    } else {
        el = el.with_background(bg);
    }
    if let Some(icon) = icon {
        el = el.child(Element::icon(icon, fg, 9.0));
    }
    el.child(label(text, 10.0, FontWeight::Medium, fg))
}

fn thread_preview(ctx: &RenderCtx<'_>, anchor: &str, item: &AttachedContextItem) -> Element {
    let tokens = ctx.tokens;
    let thread = resolve_thread_preview(ctx, item);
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
        let mut dot = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
            .with_background(accent)
            .with_radius(3.5);
        if thread.status_tone == StatusRefTone::Live {
            dot = dot
                .with_shadow(Shadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur: 6.0,
                    spread: 0.0,
                    color: accent,
                })
                .with_effects(pulse_alpha(ctx), 0.0, 0.0);
        }
        meta = meta.child(dot);
    }
    meta = meta.child(pill_badge(
        thread.status_label,
        thread.merge_queued.then_some(IconKind::GitMerge),
        tone,
        false,
        true,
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
                .with_background(blend(tokens.bg_surface, accent, 0.14))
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
            false,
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
    .with_tooltip(thread.title.clone())
    .with_style(LayoutStyle::default().w_full());

    let mut lines = vec![meta, title];

    if thread.project_name.is_some() || thread.branch.is_some() {
        let repo_chip = thread.project_name.as_ref().map(|name| {
            Element::row(Role::Region)
                .with_tooltip(format!("Repository: {name}"))
                .with_style(
                    LayoutStyle::row()
                        .gap(4.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::FolderGit2, tokens.text_secondary, 11.0))
                .child(label(name.as_str(), 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis())
        });
        let branch_chip = thread.branch.as_ref().map(|branch| {
            Element::row(Role::Region)
                .with_tooltip(format!("Branch: {branch}"))
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).min_w(0.0))
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                .child(mono_line(branch.as_str(), 10.5, tokens.text_muted).ellipsis())
        });
        let fits_one_line = match (thread.project_name.as_deref(), thread.branch.as_deref()) {
            (Some(name), Some(branch)) => {
                let repo_w = 15.0 + name.chars().count() as f32 * 5.5;
                let branch_w = 15.0 + branch.chars().count() as f32 * 6.32;
                repo_w + 8.0 + branch_w <= 296.0
            }
            _ => true,
        };
        if !fits_one_line && repo_chip.is_some() && branch_chip.is_some() {
            lines.push(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(8.0).min_w(0.0))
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
        let pulse = if ctx.ui.motion.reduced {
            1.0
        } else {
            0.675 + 0.325 * (ctx.wall_time_sec() * std::f32::consts::TAU / 1.8).cos()
        };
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
                .with_radius(3.0)
                .with_effects(pulse, 0.0, 0.0),
        );
    }
    body_row = body_row.child(
        paragraph(body_text, 12.0, body_color, 1.45)
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
    );
    let body_scroll = roger_kit::scroll_area(ctx.ui, &format!("thp-body-{anchor}"), tokens)
        .with_style(LayoutStyle::column().w_full().max_h(100.0).clip())
        .child(body_row);
    lines.push(body_scroll);

    let can_inspect = thread.exists_live || ctx.state.first_load().is_some();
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
            if can_inspect {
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
    if can_inspect && !thread.task_id.is_empty() {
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
        meta = meta.child(pill_badge(&issue.priority, None, tone, true, false, tokens));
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
                    chat_id: None,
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

fn thread_context_chip(ctx: &RenderCtx<'_>, draft: &str, item: &AttachedContextItem) -> (Element, f32) {
    let tokens = ctx.tokens;
    let id = format!("context-{}", item.id);
    let remove_id = format!("{id}-remove");
    let thread = resolve_thread_preview(ctx, item);
    let accent = Color::parse_css(&thread.accent).unwrap_or(tokens.accent_text);
    let active = ctx.is_hovered(&id)
        || ctx.is_focused(&id)
        || ctx.is_hovered(&remove_id)
        || ctx.is_focused(&remove_id);

    let indicator_child = if let (Some(bot), Some(palette)) = (thread.bot, thread.palette) {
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
            .with_border(Border::new(1.0, accent.with_alpha(0.75)))
            .with_radius(11.0)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 6.0,
                spread: 0.0,
                color: accent.with_alpha(0.42),
            })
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
            ))
    } else {
        let mut dot = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
            .with_background(accent)
            .with_radius(3.0)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 6.0,
                spread: 0.0,
                color: accent.with_alpha(0.65),
            });
        if thread.status_tone == StatusRefTone::Live {
            dot = dot.with_effects(pulse_alpha(ctx), 0.0, 0.0);
        }
        dot
    };

    let indicator = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(15.0)
                .h(15.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(indicator_child);

    let title_el = Element::text(
        thread.title.clone(),
        TextStyle {
            font: FontKind::Sans,
            size: 11.0,
            weight: FontWeight::Medium,
            line_height: 1.45,
            color: tokens.text_strong,
            align: TextAlign::Left,
            wrap: false,
        },
    )
    .ellipsis();

    let mut main = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(format!("Inspect thread {}", thread.title))
        .with_action(UiAction::OpenInspector {
            task_id: item.ref_id.clone(),
            tab: InspectorTab::Activity,
        })
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .min_w(0.0)
                .max_w(230.0)
                .align(Align::Center),
        )
        .with_radius(3.0)
        .child(indicator)
        .child(title_el);
    if let Some(card) = hover_preview(ctx, &id, item) {
        main = main.child(card);
    }

    let remove = chip_remove_button(
        ctx,
        &remove_id,
        &format!("Remove thread context {}", item.title),
        tokens.text_secondary,
        tokens.text_strong,
        ComposerAction::RemoveContext {
            draft: draft.to_string(),
            id: item.id.clone(),
        }
        .into(),
    );

    let glow_key = format!("ctx-thread-hover:{id}");
    let glow_target = if active { 1.0 } else { 0.0 };
    let glow_t = ctx.ui.motion.value(&glow_key, glow_target);
    let chip = Element::row(Role::ListItem)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 2.0))
                .gap(6.0)
                .max_w(280.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(blend(tokens.bg_chat, accent, 0.117))
        .with_border(Border::new(
            1.0,
            accent.with_alpha(0.58 + 0.24 * glow_t),
        ))
        .with_radius(tokens.radius_sm)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 10.0 + 4.0 * glow_t,
            spread: 0.0,
            color: accent.with_alpha(0.18 + 0.10 * glow_t),
        })
        .with_motion(glow_key, glow_target, glow_target, 100, Ease::Out)
        .child(diagonal_hatch(280.0, 26.0, accent.with_alpha(0.125)))
        .child(main)
        .child(remove)
        .children(thread_corner_brackets(accent));
    let est_w = (thread.title.len() as f32 * 6.5 + 56.0).min(280.0);
    (chip, est_w)
}

fn context_chip(ctx: &RenderCtx<'_>, draft: &str, item: &AttachedContextItem) -> (Element, f32) {
    if item.kind == "thread" {
        return thread_context_chip(ctx, draft, item);
    }
    let tokens = ctx.tokens;
    let id = format!("context-{}", item.id);
    let remove_id = format!("{id}-remove");
    let icon = match item.kind.as_str() {
        "linear" => IconKind::Ticket,
        "slack" => IconKind::Hash,
        "diff" => IconKind::GitBranch,
        "quote" => IconKind::Quote,
        "side_chat" => IconKind::MessagesSquare,
        "doc_comments" => IconKind::MessageSquareText,
        _ => IconKind::FileText,
    };
    let wide = matches!(item.kind.as_str(), "quote" | "side_chat" | "doc_comments");
    let max_w = if wide { 340.0 } else { 260.0 };

    let mut info = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(5.0).min_w(0.0).align(Align::Center))
        .child(
            Element::text(
                item.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.0,
                    weight: FontWeight::Medium,
                    line_height: 1.35,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    if !item.subtitle.is_empty() {
        info = info.child(
            Element::text(
                item.subtitle.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    }

    let interactive = item.kind == "linear" || item.kind == "doc_comments" || item.url.is_some();
    if interactive {
        info = info
            .with_role(Role::Button)
            .with_test_id(id.clone())
            .with_label(if item.kind == "linear" {
                format!("Preview Linear issue {}", item.title)
            } else {
                item.title.clone()
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(4.0);
        if let Some(url) = item.url.clone() {
            info = info.with_action(UiAction::Native(NativeAction::OpenExternal(url)));
        }
        if let Some(card) = hover_preview(ctx, &id, item) {
            info = info.child(card);
        }
    }
    if !item.snippet.is_empty() {
        info = info.with_tooltip(item.snippet.clone());
    }

    let remove = chip_remove_button(
        ctx,
        &remove_id,
        &format!("Remove context {}", item.title),
        tokens.text_muted,
        tokens.text_primary,
        ComposerAction::RemoveContext {
            draft: draft.to_string(),
            id: item.id.clone(),
        }
        .into(),
    );

    let mut chip = Element::row(Role::ListItem)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 4.0))
                .gap(6.0)
                .max_w(max_w)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.accent_soft)
        .with_radius(9.0)
        .child(Element::icon(icon, tokens.accent_text, 12.0))
        .child(info)
        .child(remove);
    if !interactive {
        chip = chip.with_test_id(id).with_label(item.title.clone());
    }
    let est_w = ((item.title.len() + item.subtitle.len()) as f32 * 6.8 + 58.0).min(max_w);
    (chip, est_w)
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
) -> (Element, f32) {
    let tokens = ctx.tokens;
    let id = format!("attachment-{}", file.key);
    let uploading = matches!(file.state, UploadState::Uploading);
    let failed = matches!(file.state, UploadState::Failed(_));
    let fg = if failed {
        tokens.danger
    } else {
        tokens.text_primary
    };
    let bg = if failed {
        tokens.danger.with_alpha(0.10)
    } else {
        tokens.bg_surface_hover
    };

    let ready_image = match &file.state {
        UploadState::Ready(ready) if ready.is_image => Some(ready),
        _ => None,
    };

    let name_el = Element::text(
        file.name.clone(),
        TextStyle {
            font: FontKind::Sans,
            size: 12.0,
            weight: FontWeight::Regular,
            line_height: 1.45,
            color: fg,
            align: TextAlign::Left,
            wrap: false,
        },
    )
    .ellipsis()
    .with_style(LayoutStyle::default().max_w(140.0));

    let mut chip = Element::row(Role::ListItem)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(8.0);
    if let UploadState::Failed(err) = &file.state {
        chip = chip.with_tooltip(format!("Upload failed: {err}"));
    }
    if uploading {
        chip = chip.with_effects(0.72, 0.0, 0.0);
    }

    if let Some(ready) = ready_image {
        let thumb = Element::image(ready.url.clone(), Size::new(22.0, 22.0), ObjectFit::Cover)
            .with_style(LayoutStyle::default().w(22.0).h(22.0).shrink(0.0))
            .with_radius(4.0);
        let mut open_btn = Element::row(Role::Button)
            .with_test_id(id.clone())
            .with_label(format!("Open {}", file.name))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center))
            .with_radius(4.0)
            .child(thumb)
            .child(name_el);
        if let Some(index) = images.iter().position(|image| image.id == ready.id) {
            open_btn = open_btn.with_action(
                ShellAction::OpenLightbox {
                    images: images.to_vec(),
                    index,
                }
                .into(),
            );
        }
        chip = chip.child(open_btn);
    } else {
        let lead = if failed {
            Element::icon(IconKind::AlertCircle, tokens.danger, 12.0)
        } else if uploading {
            Element::icon(IconKind::Loader2, tokens.text_primary, 12.0)
        } else {
            Element::icon(IconKind::Paperclip, tokens.text_primary, 12.0)
        };
        chip = chip
            .with_test_id(id.clone())
            .with_label(file.name.clone())
            .child(lead)
            .child(name_el);
    }

    if failed {
        let retry_id = format!("{id}-retry");
        let retry_hovered = ctx.is_hovered(&retry_id);
        let retry = ComposerAction::RetryUpload {
            draft: draft.to_string(),
            key: file.key.clone(),
        };
        chip = chip.child(
            Element::row(Role::Button)
                .with_test_id(retry_id)
                .with_label(format!("Retry uploading {}", file.name))
                .with_tooltip("Retry upload")
                .with_action(retry.into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(6.0, 1.0))
                        .gap(3.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if retry_hovered {
                    tokens.danger.with_alpha(0.16)
                } else {
                    tokens.danger.with_alpha(0.12)
                })
                .with_radius(6.0)
                .child(Element::icon(IconKind::RotateCcw, tokens.danger, 11.0))
                .child(label("Retry", 11.0, FontWeight::SemiBold, tokens.danger)),
        );
    }

    chip = chip.child(chip_remove_button(
        ctx,
        &format!("{id}-remove"),
        &format!("Remove {}", file.name),
        tokens.text_muted,
        tokens.text_primary,
        ComposerAction::RemoveAttachment {
            draft: draft.to_string(),
            key: file.key.clone(),
        }
        .into(),
    ));
    let est_w = (file.name.len() as f32 * 6.8 + if failed { 112.0 } else { 58.0 }).min(240.0);
    (chip, est_w)
}

pub fn tray(ctx: &RenderCtx<'_>, draft: &str) -> Option<Element> {
    tray_with_padding(ctx, draft, Edges::new(0.0, 4.0, 2.0, 4.0))
}

pub fn unpadded_tray(ctx: &RenderCtx<'_>, draft: &str) -> Option<Element> {
    tray_with_padding(ctx, draft, Edges::default())
}

fn tray_with_padding(ctx: &RenderCtx<'_>, draft: &str, padding: Edges) -> Option<Element> {
    let extras = ctx.state.features.composer.extras.get(draft)?;
    if extras.attachments.is_empty() && extras.context.is_empty() {
        return None;
    }
    let mut tray = Element::column(Role::Region)
        .with_test_id(format!("tray-{draft}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(5.0)
                .padding(padding)
                .align(Align::Start),
        );
    if !extras.context.is_empty() {
        let chips: Vec<_> = extras
            .context
            .iter()
            .map(|i| context_chip(ctx, draft, i))
            .collect();
        tray = tray.child(chip_strip("Attached context items", chips));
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
        let chips: Vec<_> = extras
            .attachments
            .iter()
            .map(|file| file_chip(ctx, draft, file, &images))
            .collect();
        tray = tray.child(chip_strip("Pending attachments", chips));
    }
    Some(tray)
}
