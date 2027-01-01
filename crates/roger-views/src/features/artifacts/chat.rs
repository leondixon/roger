use super::attachments::attachment_strip;
use super::editing::action;
use super::markdown;
use crate::features::chats::{
    brand_logo, interrupted, side_chat_effort_controls, thread_proposal_list,
};
use crate::features::cards::{side_chat_footer_style, ComposerSurface};
use crate::features::composer::{composer, Composer, Stop};
use crate::features::inspector::header::xs_icon_button;
use crate::features::widgets::{banner, icon_button, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DocumentAction, Edges, FontKind, FontWeight, IconKind,
    RichText, Role, SpanChip, TextAlign, TextSpan, TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    badge, label, menu, mono_line, scroll_area, split_wrapping_row, status_dot, stick_to_end,
    wrapping_row, ButtonVariant, MenuItem, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{
    format_tool_activity, OrchArtifact, OrchArtifactRevision, OrchArtifactSideChat,
    OrchArtifactSideChatEdit, OrchPlanEdit, OrchSideChatQuote, OrchTask, StreamTarget,
};
use roger_state::fields::chat_field;
use roger_state::logic::integrations::models::{
    build_side_chat_model_options, build_unified_model_families, format_task_model_label,
    resolve_side_chat_effort_picker, resolve_side_chat_model_display, strip_effort_label_suffix,
};
use roger_state::logic::plan::artifact_side_chats::{
    active_artifact_edit_count, format_quote_chip_label, group_artifact_edits_by_message,
    has_unapplied_artifact_edits, starter_prompts_for_artifact_kind, QUOTE_CHIP_LABEL_MAX,
};
use roger_state::logic::plan::inline_quote::inline_quote_ranges;
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};

const MODEL_MENU: &str = "artifact-chat-model";

pub fn editable(artifact: &OrchArtifact) -> bool {
    matches!(
        artifact.kind.as_str(),
        "design" | "mockup" | "spec" | "doc" | "mermaid" | "script"
    )
}

pub fn toggle(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let count = ctx.state.artifact_side_chats(&artifact.id).len();
    let shown = ctx.state.shown_side_chat(&artifact.id).is_some();
    let text = if count > 1 {
        format!("Side chats ({count})")
    } else {
        "Side chat".to_string()
    };
    crate::features::inspector::header::pill_chip(
        ctx,
        "artifact-side-chat",
        text,
        Some(IconKind::MessageSquare),
        shown,
        true,
        action(DocumentAction::ToggleSideChat(artifact.id.clone())),
    )
    .with_checked(Some(shown))
}

pub fn branch_bar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    if ctx.state.is_document_artifact(artifact) {
        return None;
    }
    let tokens = ctx.tokens;
    let chat = ctx.state.shown_side_chat(&artifact.id)?;
    let count = active_artifact_edit_count(chat);
    if chat.status != "open" || (count == 0 && chat.draft_content.is_none()) {
        return None;
    }
    let base = ctx.state.features.artifacts.documents.view_base;
    let edits = if count == 1 { "edit" } else { "edits" };
    let (warn_bg, warn_border, _) = Tone::Warning.colors(tokens);
    let toggle_id = "artifact-branch-view";
    let toggle_hovered = ctx.is_hovered(toggle_id);
    let toggle = Element::row(Role::Button)
        .with_test_id(toggle_id)
        .with_label(if base { "Back to branch" } else { "View base" })
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 1.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if toggle_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .with_action(action(DocumentAction::ViewBase(!base)))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::text(
            if base { "Back to branch" } else { "View base" },
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.45,
                color: if toggle_hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    let pill = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::new(3.75, 4.0, 3.75, 9.0))
                .gap(7.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(warn_bg)
        .with_border(Border::new(1.0, warn_border))
        .with_radius(999.0)
        .child(status_dot(Tone::Warning, 6.0, tokens))
        .child(Element::text(
            format!("Branch · {count} live {edits}"),
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.45,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(toggle);
    Some(
        Element::column(Role::Region)
            .with_test_id("artifact-branch")
            .with_label("Side chat branch")
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .with_background(tokens.bg_surface)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(14.0, 6.0))
                            .align(Align::Center),
                    )
                    .child(pill),
            )
            .child(roger_kit::divider(tokens)),
    )
}

pub fn pane(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    if ctx.state.is_document_artifact(artifact) {
        return doc_pane(ctx, task, artifact, chat);
    }
    let tokens = ctx.tokens;
    let open = chat.status == "open";
    let width = (ctx.viewport.width * 0.38).clamp(350.0, 450.0);
    let mut inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .child(tabs(ctx, artifact, chat))
        .child(roger_kit::divider(tokens))
        .child(anchor(ctx, artifact, chat))
        .child(roger_kit::divider(tokens));
    if let Some(note) = chat.conflict_note.as_deref() {
        inner = inner.child(banner(
            ctx,
            "artifact-chat-conflict",
            Tone::Warning,
            "Side chat conflict",
            note,
            Vec::new(),
        ));
    }
    inner = inner.child(messages(ctx, task, artifact, chat));
    if open {
        inner = inner
            .child(roger_kit::divider(tokens))
            .child(input(ctx, task, artifact, chat));
    }
    if let Some(foot) = footer(ctx, artifact, chat) {
        inner = inner.child(roger_kit::divider(tokens)).child(foot);
    }
    let left_border = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);
    let narrow = ctx.viewport.width <= 780.0;
    let mut pane_style = if narrow {
        LayoutStyle::row().w_full().h_full().grow(1.0).clip()
    } else {
        LayoutStyle::row().w(width).h_full().shrink(0.0).clip()
    };
    pane_style.min_width = roger_layout::Dim::Px(0.0);
    let mut pane = Element::row(Role::Region)
        .with_test_id("artifact-chat")
        .with_label(format!("Artifact side chat: {}", chat.title))
        .with_style(pane_style)
        .with_background(tokens.bg_surface);
    if !narrow {
        pane = pane.child(left_border);
    }
    pane = pane.child(inner);
    pane.interact_mut().escape = Some(action(DocumentAction::CloseSideChat(artifact.id.clone())));
    pane
}

fn floating_card_shell(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    label_text: String,
    artifact_id: &str,
    content: Element,
) -> Element {
    let tokens = ctx.tokens;
    let narrow = ctx.viewport.width <= 780.0;
    let width = (ctx.viewport.width * 0.36).clamp(360.0, 416.0);
    let mut wrap_style = if narrow {
        LayoutStyle::row()
            .w_full()
            .h_full()
            .grow(1.0)
            .padding(Edges::all(10.0))
            .clip()
    } else {
        LayoutStyle::row()
            .w(width)
            .h_full()
            .shrink(0.0)
            .padding(Edges::all(10.0))
            .clip()
    };
    wrap_style.min_width = roger_layout::Dim::Px(0.0);
    let card = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .child(content);
    let mut shell = Element::row(Role::Region)
        .with_test_id(test_id)
        .with_label(label_text)
        .with_style(wrap_style)
        .with_background(tokens.bg_chat)
        .child(card);
    shell.interact_mut().escape = Some(action(DocumentAction::CloseSideChat(
        artifact_id.to_string(),
    )));
    shell
}

fn doc_pane(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let open = chat.status == "open";
    let resolved = chat.status == "resolved" || chat.status == "applied";
    let mut inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .child(doc_header(ctx, artifact, chat))
        .child(roger_kit::divider(tokens))
        .child(anchor(ctx, artifact, chat))
        .child(roger_kit::divider(tokens));
    if let Some(note) = chat.conflict_note.as_deref() {
        inner = inner.child(banner(
            ctx,
            "artifact-chat-conflict",
            Tone::Warning,
            "Side chat conflict",
            note,
            Vec::new(),
        ));
    }
    inner = inner.child(messages(ctx, task, artifact, chat));
    if open && ctx.state.show_resolve_card_for(&chat.id) {
        inner = inner.child(resolve_card(ctx, artifact, chat));
    }
    if open {
        inner = inner
            .child(roger_kit::divider(tokens))
            .child(input(ctx, task, artifact, chat));
    } else if resolved {
        inner = inner
            .child(roger_kit::divider(tokens))
            .child(resolved_footer(ctx, artifact, chat));
    }
    floating_card_shell(
        ctx,
        "artifact-chat",
        format!("Artifact side chat: {}", chat.title),
        &artifact.id,
        inner,
    )
}

fn doc_header(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let open = chat.status == "open";
    let (counter, total) = if open {
        let list = ctx.state.open_artifact_side_chats(&artifact.id);
        let idx = list
            .iter()
            .position(|c| c.id == chat.id)
            .map_or(1, |i| i + 1);
        let len = list.len().max(1);
        (format!("{idx} of {len}"), len)
    } else {
        let list = ctx.state.resolved_artifact_side_chats(&artifact.id);
        let idx = list
            .iter()
            .position(|c| c.id == chat.id)
            .map_or(1, |i| i + 1);
        let len = list.len().max(1);
        (format!("History {idx} of {len}"), len)
    };
    let dot_color = if open { tokens.spark } else { tokens.success };
    let heading = chat
        .anchor
        .as_ref()
        .and_then(|a| a.section_heading.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(&chat.title);
    let mut bar = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .h(40.0)
            .shrink(0.0)
            .padding(Edges::xy(12.0, 0.0))
            .gap(6.0)
            .align(Align::Center),
    );
    if ctx.viewport.width <= 780.0 {
        bar = bar.child(icon_button(
            ctx,
            "artifact-chat-back",
            "Back to artifact",
            IconKind::ArrowLeft,
            action(DocumentAction::CloseSideChat(artifact.id.clone())),
        ));
    }
    let step_disabled = total <= 1;
    let prev_btn = xs_icon_button(
        ctx,
        "note-prev",
        "Previous note",
        IconKind::ChevronLeft,
        12.0,
        action(DocumentAction::StepSideChat {
            artifact_id: artifact.id.clone(),
            delta: -1,
        }),
    )
    .with_disabled(step_disabled);
    let next_btn = xs_icon_button(
        ctx,
        "note-next",
        "Next note",
        IconKind::ChevronRight,
        12.0,
        action(DocumentAction::StepSideChat {
            artifact_id: artifact.id.clone(),
            delta: 1,
        }),
    )
    .with_disabled(step_disabled);
    let resolve_btn = if open {
        xs_icon_button(
            ctx,
            "note-resolve-toggle",
            "Resolve thread",
            IconKind::Check,
            12.0,
            action(DocumentAction::ResolveSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            }),
        )
    } else {
        xs_icon_button(
            ctx,
            "note-resolve-toggle",
            "Reopen thread",
            IconKind::RotateCcw,
            12.0,
            action(DocumentAction::ReopenSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            }),
        )
    };
    bar.child(
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
            .with_background(dot_color)
            .with_radius(3.5),
    )
    .child(label(
        counter,
        tokens.size_2xs,
        FontWeight::SemiBold,
        dot_color,
    ))
    .child(label(
        heading,
        tokens.size_xs,
        FontWeight::Medium,
        tokens.text_strong,
    )
    .ellipsis())
    .child(roger_kit::spacer())
    .child(prev_btn)
    .child(next_btn)
    .child(resolve_btn)
    .child(xs_icon_button(
        ctx,
        "artifact-chat-close",
        "Close note",
        IconKind::X,
        12.0,
        action(DocumentAction::CloseSideChat(artifact.id.clone())),
    ))
}

fn resolve_card(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let confirm_id = "note-resolve-confirm";
    let hovered = ctx.is_hovered(confirm_id);
    let focused = ctx.is_focused(confirm_id);
    let resolve_btn = Element::row(Role::Button)
        .with_test_id(confirm_id)
        .with_label("Resolve thread")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if hovered {
            tokens.success.with_alpha(0.88)
        } else {
            tokens.success
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action(DocumentAction::ResolveSideChat {
            artifact_id: artifact.id.clone(),
            chat_id: chat.id.clone(),
        }))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Check, tokens.text_on_accent, 11.0))
        .child(label(
            "Resolve thread",
            tokens.size_xs,
            FontWeight::Medium,
            tokens.text_on_accent,
        ));
    let card = Element::column(Role::Region)
        .with_test_id("note-resolve-card")
        .with_label("Fix applied to document")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(12.0, 10.0))
                .gap(8.0),
        )
        .with_background(tokens.success.with_alpha(0.09))
        .with_border(Border::new(1.0, tokens.success.with_alpha(0.32)))
        .with_radius(tokens.radius_md)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                        .with_background(tokens.success)
                        .with_radius(3.0),
                )
                .child(label(
                    "Fix applied to document",
                    tokens.size_xs,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )),
        )
        .child(wrapped(
            "Resolve to clear this highlight and save to history.",
            tokens.size_2xs,
            tokens.text_secondary,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::End),
                )
                .child(small_button(
                    ctx,
                    "note-keep-open",
                    "Keep open",
                    ButtonVariant::Ghost,
                    None,
                    action(DocumentAction::DismissResolveCard(chat.id.clone())),
                ))
                .child(resolve_btn),
        );
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(14.0, 8.0)),
        )
        .child(card)
}

fn resolved_footer(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let status = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0),
        )
        .child(status_dot(Tone::Success, 6.0, tokens))
        .child(
            text_line(
                "Resolved · Saved in history",
                tokens.size_xs,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    let buttons = wrapping_row(6.0)
        .child(small_button(
            ctx,
            "note-all-history",
            "All history",
            ButtonVariant::Ghost,
            None,
            action(DocumentAction::OpenAnnotationHistory(artifact.id.clone())),
        ))
        .child(small_button(
            ctx,
            "note-reopen-btn",
            "Reopen",
            ButtonVariant::Secondary,
            None,
            action(DocumentAction::ReopenSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            }),
        ));
    let mut row = split_wrapping_row(6.0)
        .with_test_id("note-resolved-footer")
        .child(status)
        .child(buttons);
    row.style = row.style.shrink(0.0).padding(Edges::xy(14.0, 10.0));
    row
}

pub fn history_pane(
    ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    artifact: &OrchArtifact,
) -> Element {
    let tokens = ctx.tokens;
    let resolved = ctx.state.resolved_artifact_side_chats(&artifact.id);
    let mut commits: Vec<&OrchArtifactRevision> = ctx
        .state
        .features
        .artifacts
        .revisions
        .get(&artifact.id)
        .map(|revs| revs.iter().collect())
        .unwrap_or_default();
    commits.sort_by_key(|rev| std::cmp::Reverse(rev.version));

    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(40.0)
                .shrink(0.0)
                .padding(Edges::xy(14.0, 0.0))
                .gap(7.0)
                .align(Align::Center),
        )
        .child(Element::icon(IconKind::History, tokens.text_secondary, 13.0))
        .child(label(
            "History",
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(roger_kit::spacer())
        .child(xs_icon_button(
            ctx,
            "artifact-history-close",
            "Close history",
            IconKind::X,
            12.0,
            action(DocumentAction::CloseSideChat(artifact.id.clone())),
        ));

    let section_title = |title: &str, count: usize| {
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
            .child(
                Element::text(
                    title,
                    TextStyle {
                        font: FontKind::Sans,
                        size: tokens.size_2xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )
                .with_letter_spacing_em(0.04),
            )
            .child(badge(count.to_string(), Tone::Muted, tokens))
    };

    let mut notes_section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
        .child(section_title("RESOLVED NOTES", resolved.len()));
    if resolved.is_empty() {
        notes_section = notes_section.child(
            text_line("No resolved notes yet.", tokens.size_xs, tokens.text_muted)
                .with_test_id("history-resolved-empty"),
        );
    } else {
        for chat in resolved {
            notes_section = notes_section.child(history_note_card(ctx, artifact, chat));
        }
    }

    let mut commits_section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
        .child(section_title("DOCUMENT COMMITS", commits.len()));
    if commits.is_empty() {
        commits_section = commits_section.child(
            text_line("No commits recorded yet.", tokens.size_xs, tokens.text_muted)
                .with_test_id("history-commits-empty"),
        );
    } else {
        for rev in commits {
            commits_section = commits_section.child(history_commit_card(ctx, artifact, rev));
        }
    }

    let mut list = scroll_area(ctx.ui, "artifact-history-list", tokens);
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::all(14.0);
    list.style.gap = 16.0;
    list = list.child(notes_section).child(commits_section);

    let inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .child(head)
        .child(roger_kit::divider(tokens))
        .child(list);

    floating_card_shell(
        ctx,
        "artifact-history-pane",
        "History".to_string(),
        &artifact.id,
        inner,
    )
}

fn history_note_card(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("history-note-{}", chat.id);
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let title = chat
        .anchor
        .as_ref()
        .and_then(|a| a.section_heading.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(&chat.title);
    let applied = chat.edits.iter().any(|edit| edit.applied_at.is_some());
    let timestamp = chat.resolved_at.as_deref().unwrap_or(&chat.updated_at);
    let age = format_relative_time(timestamp, ctx.state.now_ms, ctx.state.utc_offset_minutes);
    let msg_count = chat.messages.len();
    let msg_label = if msg_count == 1 {
        "1 message".to_string()
    } else {
        format!("{msg_count} messages")
    };

    let mut top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.success)
                .with_radius(3.0),
        )
        .child(
            label(title, tokens.size_xs, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
        )
        .child(roger_kit::spacer());
    if applied {
        top = top.child(badge("Applied", Tone::Success, tokens));
    }
    if !age.is_empty() {
        top = top.child(
            text_line(age, tokens.size_2xs, tokens.text_muted).with_tooltip(format_full_timestamp(
                timestamp,
                ctx.state.utc_offset_minutes,
            )),
        );
    }

    let mut card = Element::column(Role::ListItem)
        .with_test_id(id)
        .with_label(title.to_string())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 8.0))
                .gap(5.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_chat
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_md)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_action(action(DocumentAction::SelectSideChat {
            artifact_id: artifact.id.clone(),
            chat_id: chat.id.clone(),
        }))
        .child(top);
    if let Some(quote) = chat
        .anchor
        .as_ref()
        .and_then(|a| a.text.as_deref())
        .filter(|q| !q.is_empty())
    {
        let snippet: String = quote.chars().take(120).collect();
        card = card.child(roger_kit::paragraph(
            format!("“{snippet}”"),
            tokens.size_2xs,
            tokens.text_secondary,
            1.4,
        ));
    }
    card.child(text_line(msg_label, tokens.size_2xs, tokens.text_muted))
}

fn history_commit_card(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    rev: &OrchArtifactRevision,
) -> Element {
    let tokens = ctx.tokens;
    let is_head = rev.version == artifact.version;
    let is_initial = rev.version <= 1;
    let summary = rev
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| roger_state::logic::threads::status_ref_text::strip_status_refs(s).into_owned())
        .unwrap_or_else(|| {
            if is_initial {
                "Initial commit".to_string()
            } else {
                "Edited document".to_string()
            }
        });
    let by_user = rev.author == "user";
    let who = if by_user { "You" } else { "Agent" };
    let who_color = if by_user {
        tokens.success
    } else {
        tokens.accent_text
    };
    let age = format_relative_time(
        &rev.created_at,
        ctx.state.now_ms,
        ctx.state.utc_offset_minutes,
    );

    let mut top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(Element::icon(
            IconKind::GitCommitHorizontal,
            tokens.text_muted,
            12.0,
        ))
        .child(
            roger_kit::paragraph(summary, tokens.size_xs, tokens.text_strong, 1.35)
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );
    if is_head {
        top = top.child(badge("Latest", Tone::Neutral, tokens));
    }

    let mut meta = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Center))
        .child(label(who, tokens.size_2xs, FontWeight::Medium, who_color));
    if !age.is_empty() {
        meta = meta
            .child(text_line("·", tokens.size_2xs, tokens.text_muted))
            .child(
                text_line(age, tokens.size_2xs, tokens.text_muted).with_tooltip(
                    format_full_timestamp(&rev.created_at, ctx.state.utc_offset_minutes),
                ),
            );
    }

    let mut card = Element::column(Role::ListItem)
        .with_test_id(format!("history-commit-{}", rev.version))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 8.0))
                .gap(6.0),
        )
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(top)
        .child(meta);

    if !rev.content_edits.is_empty() {
        card = card.children(compact_diff_blocks(ctx, &rev.content_edits));
    }

    if !is_head {
        let comparing = ctx
            .state
            .features
            .artifacts
            .documents
            .comparison(&artifact.id)
            .is_some_and(|c| c.version == rev.version);
        let restoring = ctx.state.features.artifacts.documents.restoring;
        let actions = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
            .child(small_button(
                ctx,
                &format!("history-commit-{}-compare", rev.version),
                if comparing { "Comparing" } else { "Compare" },
                if comparing {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                },
                Some(IconKind::Columns2),
                action(DocumentAction::Compare {
                    artifact_id: artifact.id.clone(),
                    version: if comparing { None } else { Some(rev.version) },
                }),
            ))
            .child(
                small_button(
                    ctx,
                    &format!("history-commit-{}-restore", rev.version),
                    "Restore",
                    ButtonVariant::Ghost,
                    Some(IconKind::RotateCcw),
                    action(DocumentAction::Restore {
                        artifact_id: artifact.id.clone(),
                        version: rev.version,
                    }),
                )
                .with_disabled(restoring),
            );
        card = card.child(actions);
    }
    card
}

fn compact_diff_blocks(ctx: &RenderCtx<'_>, edits: &[OrchPlanEdit]) -> Vec<Element> {
    let tokens = ctx.tokens;
    let block = |sign: &str, text: &str, color: Color| {
        Element::row(Role::Region)
            .with_value(text.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(color.with_alpha(0.1))
            .with_radius(6.0)
            .child(mono_line(sign, 11.5, color))
            .child(
                roger_kit::paragraph(text, tokens.size_xs, tokens.text_primary, 1.4)
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            )
    };
    let mut blocks = Vec::new();
    for edit in edits {
        if let Some(heading) = edit.section_heading.as_deref().filter(|h| !h.is_empty()) {
            blocks.push(label(
                heading,
                tokens.size_2xs,
                FontWeight::Medium,
                tokens.text_muted,
            ));
        }
        if !edit.before.trim().is_empty() {
            blocks.push(block("-", &edit.before, tokens.danger));
        }
        if !edit.after.trim().is_empty() {
            blocks.push(block("+", &edit.after, tokens.success));
        }
    }
    blocks
}

fn tabs(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, shown: &OrchArtifactSideChat) -> Element {
    let tokens = ctx.tokens;
    let mut list = Element::row(Role::TabList)
        .with_label("Artifact side chats")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .gap(10.0)
                .align(Align::Stretch)
                .clip(),
        )
        .arrow_navigation(true);
    for chat in ctx.state.artifact_side_chats(&artifact.id) {
        let selected = chat.id == shown.id;
        let id = format!("artifact-chat-tab-{}", chat.id);
        let hovered = ctx.is_hovered(&id);
        let focused = ctx.is_focused(&id);
        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let target = StreamTarget::ArtifactSideChat {
            chat_id: chat.id.clone(),
        };
        let mut row = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .px(2.0)
                .align(Align::Center),
        );
        if ctx.state.features.chats.live_reply(&target).is_some() {
            row = row.child(text_line("…", tokens.size_xs, tokens.accent_text));
        } else if has_unapplied_artifact_edits(chat) {
            row = row.child(status_dot(Tone::Warning, 6.0, tokens));
        } else if chat.status != "open" || chat.sent_to_thread_at.is_some() {
            row = row.child(status_dot(Tone::Success, 6.0, tokens));
        }
        row = row.child(
            label(
                chat.title.clone(),
                tokens.size_xs,
                if selected {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                fg,
            )
            .ellipsis(),
        );
        let underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(1.5).shrink(0.0))
            .with_background(if selected {
                tokens.accent_color
            } else {
                Color::TRANSPARENT
            });
        let tab = Element::column(Role::Tab)
            .with_test_id(id)
            .with_label(chat.title.clone())
            .with_style(
                LayoutStyle::column()
                    .h_full()
                    .max_w(156.0)
                    .min_w(0.0)
                    .shrink(1.0)
                    .clip(),
            )
            .with_action(action(DocumentAction::SelectSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            }))
            .with_selected(selected)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .child(row)
            .child(underline);
        list = list.child(tab);
    }
    let add_btn = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(xs_icon_button(
            ctx,
            "artifact-chat-new",
            "New side chat tab",
            IconKind::Plus,
            13.0,
            action(DocumentAction::NewSideChat(artifact.id.clone())),
        ));
    let mut bar = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .h(39.0)
            .min_w(0.0)
            .shrink(0.0)
            .padding(Edges::new(0.0, 12.0, 0.0, 18.0))
            .gap(10.0)
            .align(Align::Center),
    );
    if ctx.viewport.width <= 780.0 {
        bar = bar.child(icon_button(
            ctx,
            "artifact-chat-back",
            "Back to artifact",
            IconKind::ArrowLeft,
            action(DocumentAction::CloseSideChat(artifact.id.clone())),
        ));
    }
    bar.child(list).child(add_btn).child(icon_button(
        ctx,
        "artifact-chat-close",
        "Close side chat",
        IconKind::X,
        action(DocumentAction::CloseSideChat(artifact.id.clone())),
    ))
}

fn model_row(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let pick = |model| {
        action(DocumentAction::SetSideChatModel {
            artifact_id: artifact.id.clone(),
            chat_id: chat.id.clone(),
            model,
        })
    };
    let current = chat.model_override.as_deref().unwrap_or_default();
    let fixed = chat.status != "open" || streaming(ctx, chat);
    model_picker(ctx, MODEL_MENU, &task.model, current, fixed, pick)
}

pub(crate) fn model_picker(
    ctx: &RenderCtx<'_>,
    prefix: &str,
    task_model: &str,
    current: &str,
    disabled: bool,
    pick: impl Fn(Option<String>) -> UiAction,
) -> Element {
    let state = ctx.state;
    let models = state.features.settings.models.as_ref();
    let named = |id: &str, fallback: &str| {
        let label = format_task_model_label(id, models);
        if label.is_empty() {
            fallback.to_string()
        } else {
            label
        }
    };
    let task_label = named(task_model, "Default");
    let (fast_agent, sub_model) = state.settings.as_ref().map_or(("", ""), |settings| {
        let chat_fast = settings.orchestration_chat_fast_model.trim();
        if chat_fast.is_empty() {
            (
                settings.orchestration_easy_agent.trim(),
                settings.orchestration_easy_model.trim(),
            )
        } else {
            (settings.orchestration_chat_fast_agent.trim(), chat_fast)
        }
    });
    let families = build_unified_model_families(
        models,
        &state.agents,
        state.features.settings.integrations.as_ref(),
    );
    let effort_picker =
        resolve_side_chat_effort_picker(current, "", task_model, fast_agent, sub_model, &families);
    let fast_label = named(sub_model, "Sub model");
    let display = resolve_side_chat_model_display(current, &[], &task_label, &fast_label, models);
    let model_label = if effort_picker.is_some() {
        strip_effort_label_suffix(&display.label)
    } else {
        display.label.clone()
    };
    let id = format!("{prefix}-button");
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(&id);
    let open = ctx.ui.popovers.anchor(prefix).is_some();
    let fg = if hovered || open {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label("Side chat model")
        .with_tooltip(display.title)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(7.0)
                .gap(6.0)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered || open {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_sm)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: prefix.into(),
            anchor: AnchorTo::Node(id.clone()),
        }))
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(ctx.is_focused(&id))
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        });
    button = button.children(brand_logo(display.brand, 12.0, tokens));
    button = button.child(label(model_label, tokens.size_xs, FontWeight::Medium, fg).ellipsis());
    if let Some(tag) = display.tag {
        button = button.child(label(
            tag,
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    button = button.child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0));
    if disabled {
        button = button.with_effects(0.5, 0.0, 0.0);
    }
    let mut row = wrapping_row(6.0).child(button);
    row.style = row.style.w_full().shrink(0.0);
    if let Some(picker) = &effort_picker {
        let effort_button = format!("{prefix}-effort-button");
        let effort_menu = format!("{prefix}-effort-menu");
        let effort_prefix = format!("{prefix}-effort");
        row = row.children(side_chat_effort_controls(
            ctx,
            &effort_button,
            &effort_menu,
            &effort_prefix,
            picker,
            disabled,
            |value| pick(Some(value)),
        ));
    }
    if ctx.ui.popovers.anchor(prefix).is_some() {
        let items = build_side_chat_model_options(
            &families,
            &task_label,
            &fast_label,
            !sub_model.is_empty(),
            current,
            models,
        )
        .into_iter()
        .map(|option| {
            let mut item = MenuItem::new(
                format!("{prefix}-{}", option.value),
                option.label,
                pick(Some(option.value.clone()).filter(|value| !value.is_empty())),
            )
            .checked(option.value == current);
            if let Some(hint) = option.subtitle {
                item = item.hint(hint);
            }
            item
        })
        .collect();
        let placement = Placement {
            side: Side::Top,
            align: Align::Start,
            offset: 4.0,
        };
        row = row.children(menu(ctx.ui, prefix, placement, items, ctx.tokens));
    }
    row
}

fn anchor(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, chat: &OrchArtifactSideChat) -> Element {
    let tokens = ctx.tokens;
    let tint = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.02),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.02),
    };
    let Some(anchor) = chat.anchor.as_ref() else {
        let kind_badge = Element::row(Role::Badge)
            .with_label(artifact.kind.clone())
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 1.0))
                    .shrink(0.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_sm)
            .child(label(
                artifact.kind.to_lowercase(),
                10.5,
                FontWeight::Medium,
                tokens.text_muted,
            ));
        return Element::column(Role::Region)
            .with_test_id("artifact-chat-anchor")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(18.0, 8.0))
                    .gap(6.0),
            )
            .with_background(tint)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(8.0)
                            .align(Align::Center)
                            .justify(Justify::SpaceBetween),
                    )
                    .child(
                        label(
                            artifact.title.clone(),
                            tokens.size_xs,
                            FontWeight::Medium,
                            tokens.text_secondary,
                        )
                        .ellipsis(),
                    )
                    .child(kind_badge),
            );
    };
    let element = anchor.kind == "element";
    let heading = if element {
        let name = anchor.element_label.as_deref().unwrap_or(&anchor.label);
        format!("Inspect · {name}")
    } else {
        anchor
            .section_heading
            .clone()
            .unwrap_or_else(|| "Passage".to_string())
    };
    let mut source_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .child(
            label(
                heading,
                tokens.size_xs,
                FontWeight::Medium,
                tokens.text_secondary,
            )
            .ellipsis(),
        );
    let jump_text = anchor
        .text
        .clone()
        .filter(|text| !text.is_empty())
        .or_else(|| element.then(|| anchor.selector.clone().unwrap_or_default()));
    if let Some(text) = jump_text {
        let name = if element {
            anchor.element_label.as_deref().unwrap_or(&anchor.label)
        } else {
            anchor.section_heading.as_deref().unwrap_or("anchor")
        };
        let show = DocumentAction::ShowPassage {
            artifact_id: artifact.id.clone(),
            text,
            heading: anchor.section_heading.clone(),
        };
        let view_id = "artifact-chat-view";
        let hovered = ctx.is_hovered(view_id);
        let fg = if hovered {
            tokens.text_strong
        } else {
            tokens.text_muted
        };
        let link = Element::row(Role::Button)
            .with_test_id(view_id)
            .with_label(format!("View {name} in artifact"))
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 3.0))
                    .margin(Edges::new(-3.0, -6.0, -3.0, 0.0))
                    .gap(4.0)
                    .shrink(0.0)
                    .align(Align::Center),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_radius(tokens.radius_sm)
            .with_action(action(show))
            .with_focusable(true)
            .with_focused(ctx.is_focused(view_id))
            .with_cursor(CursorKind::Pointer)
            .child(label("View in artifact", tokens.size_xs, FontWeight::Medium, fg))
            .child(Element::icon(IconKind::ArrowUpRight, fg, 11.0));
        source_row = source_row.child(link);
    }
    let mut block = Element::column(Role::Region)
        .with_test_id("artifact-chat-anchor")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .padding(Edges::xy(18.0, 10.0))
                .gap(6.0),
        )
        .with_background(tint)
        .child(source_row);
    if element {
        let meta: Vec<&str> = [
            anchor.selector.as_deref(),
            anchor.variant_id.as_deref().filter(|v| *v != "default"),
            anchor.viewport.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !meta.is_empty() {
            block = block.child(
                text_line(meta.join(" · "), tokens.size_xs, tokens.text_muted).ellipsis(),
            );
        }
    }
    block
}

fn streaming(ctx: &RenderCtx<'_>, chat: &OrchArtifactSideChat) -> bool {
    let target = StreamTarget::ArtifactSideChat {
        chat_id: chat.id.clone(),
    };
    ctx.state.features.chats.live_reply(&target).is_some()
}

fn messages(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let target = StreamTarget::ArtifactSideChat {
        chat_id: chat.id.clone(),
    };
    let live = ctx.state.shown_reply(&target);
    let mut list = scroll_area(ctx.ui, "artifact-chat-messages", tokens);
    list.style.flex_grow = 1.0;
    list.style.gap = 14.0;
    list.style.padding = Edges::xy(18.0, 14.0);
    if chat.messages.is_empty() && live.is_none() {
        list.style.justify_content = Justify::Center;
        list = list.child(intro(ctx, artifact, chat));
    }
    let mut list = stick_to_end(list, ctx.ui, chat.id.clone());
    let edits = group_artifact_edits_by_message(chat);
    for message in &chat.messages {
        let key = format!("artifact-chat:{}", message.id);
        if message.role == "user" {
            list = list.child(
                said(ctx, &artifact.id, &message.content, &message.quotes)
                    .children(attachment_strip(ctx, &key, &message.attachments)),
            );
            continue;
        }
        let mut reply = Element::column(Role::ListItem)
            .with_test_id(key.clone())
            .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
            .child(markdown(ctx, task, key, &message.content));
        for edit in edits
            .by_message_id
            .get(message.id.as_str())
            .into_iter()
            .flatten()
        {
            reply = reply.child(receipt(ctx, artifact, chat, edit));
        }
        if let Some(proposals) = thread_proposal_list(ctx, &message.thread_proposals) {
            reply = reply.child(proposals);
        }
        list = list.child(reply);
    }
    if let Some(live) = live {
        if let Some(prompt) = live.prompt.as_deref() {
            list = list.child(said(ctx, &artifact.id, prompt, &[]));
        }
        if !live.text.is_empty() {
            let key = format!("artifact-chat-live:{}", chat.id);
            list = list.child(markdown(ctx, task, key, &live.text));
        }
        if let Some(live_proposals) = ctx.state.features.chats.live_proposals.get(&target.key()) {
            if let Some(proposals) = thread_proposal_list(ctx, live_proposals) {
                list = list.child(proposals);
            }
        }
        if live.interrupted {
            let mut notice = interrupted(ctx);
            notice.style.width = roger_layout::Dim::Percent(100.0);
            notice.style.min_width = roger_layout::Dim::Px(0.0);
            notice.style.flex_grow = 0.0;
            notice.style.flex_shrink = 0.0;
            list = list.child(notice);
        } else {
            let tool = live.tool_calls.last().map(format_tool_activity);
            let thought = live.thoughts.last().map(|thought| thought.trim());
            let status = tool
                .filter(|title| !title.is_empty())
                .or_else(|| {
                    thought
                        .filter(|thought| !thought.is_empty())
                        .map(|text| text.chars().take(100).collect())
                })
                .unwrap_or_else(|| "Thinking…".to_string());
            list = list.child(
                wrapped(status, tokens.size_xs, tokens.text_muted)
                    .with_style(LayoutStyle::default().w_full().min_w(0.0).shrink(0.0))
                    .with_test_id("artifact-chat-status"),
            );
        }
    }
    for edit in edits.unlinked {
        list = list.child(receipt(ctx, artifact, chat, edit));
    }
    if let Some(err) = ctx.state.features.chats.reply_error(&target) {
        let (bg, border, fg) = Tone::Danger.colors(tokens);
        let mut text = wrapped(err, tokens.size_xs, fg);
        text.style.flex_grow = 1.0;
        text.style.min_width = roger_layout::Dim::Px(0.0);
        let mut row = Element::row(Role::Alert)
            .with_test_id("artifact-chat-error")
            .with_label(err.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(text);
        if ctx.state.can_retry_reply(&target) {
            row = row.child(small_button(
                ctx,
                "artifact-chat-error-retry",
                "Try again",
                ButtonVariant::Secondary,
                None,
                roger_core::ChatsAction::RetryStream {
                    target: target.clone(),
                }
                .into(),
            ));
        }
        list = list.child(row);
    }
    list.selection_region(format!("artifact-side:{}", chat.id))
}

fn intro(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, chat: &OrchArtifactSideChat) -> Element {
    let tokens = ctx.tokens;
    let title = match chat.anchor.as_ref().map(|anchor| anchor.kind.as_str()) {
        Some("element") => "Inspect or refine this element",
        Some("text") => "Ask about this passage or refine it live",
        _ => "Ask about this artifact",
    };
    let description = if editable(artifact) {
        "Edits stay on this side-chat branch until you apply them to the artifact."
    } else {
        "Discuss findings here and send takeaways back to the thread when ready."
    };
    let intro = Element::column(Role::Region)
        .with_test_id("artifact-chat-empty")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .gap(6.0)
                .align(Align::Start),
        )
        .child(label(
            title,
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(wrapped(description, tokens.size_xs, tokens.text_secondary));
    if chat.status != "open" {
        return intro;
    }
    let chip_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.03),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.03),
    };
    let starters = starter_prompts_for_artifact_kind(&artifact.kind);
    let mut list = wrapping_row(6.0);
    list.style = list
        .style
        .w_full()
        .shrink(0.0)
        .margin(Edges::new(2.0, 0.0, 0.0, 0.0));
    for (index, prompt) in starters.into_iter().enumerate() {
        let id = format!("artifact-chat-starter-{index}");
        let hovered = ctx.is_hovered(&id);
        let focused = ctx.is_focused(&id);
        list = list.child(
            Element::row(Role::Button)
                .with_test_id(id)
                .with_label(prompt)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(10.0, 5.0))
                        .min_w(0.0)
                        .max_w_full()
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    chip_bg
                })
                .with_border(Border::new(
                    1.0,
                    if focused {
                        tokens.focus_ring
                    } else if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(tokens.radius_md)
                .with_action(action(DocumentAction::UseStarter {
                    chat_id: chat.id.clone(),
                    prompt: prompt.to_string(),
                }))
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .child(
                    label(
                        prompt,
                        tokens.size_xs,
                        FontWeight::Medium,
                        if hovered {
                            tokens.text_strong
                        } else {
                            tokens.text_primary
                        },
                    )
                    .ellipsis(),
                ),
        );
    }
    intro.child(list)
}

fn said(
    ctx: &RenderCtx<'_>,
    artifact_id: &str,
    content: &str,
    quotes: &[OrchSideChatQuote],
) -> Element {
    let tokens = ctx.tokens;
    let mut wrap = Element::column(Role::ListItem)
        .with_label(content)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .gap(6.0)
                .align(Align::End),
        );
    if !quotes.is_empty() {
        let mut chips = wrapping_row(6.0);
        chips.style = chips.style.w_full().justify(Justify::End).shrink(0.0);
        for quote in quotes {
            chips = chips.child(
                badge(
                    format_quote_chip_label(quote, QUOTE_CHIP_LABEL_MAX),
                    Tone::Muted,
                    tokens,
                )
                .with_tooltip("⌘+Click to jump to section")
                .on_cmd_click(
                    roger_core::ChatsAction::JumpToQuote {
                        quote: quote.text.clone().unwrap_or_else(|| quote.label.clone()),
                        region: None,
                        decision_id: None,
                        artifact_id: Some(artifact_id.to_string()),
                        heading: quote.section_heading.clone(),
                    }
                    .into(),
                ),
            );
        }
        wrap = wrap.child(chips);
    }
    if !content.is_empty() {
        let mut bubble_style = LayoutStyle::column()
            .shrink(0.0)
            .padding(Edges::xy(12.0, 7.0));
        bubble_style.max_width = roger_layout::Dim::Percent(82.0);
        let style = TextStyle {
            font: FontKind::Sans,
            size: tokens.size_ui,
            weight: FontWeight::Regular,
            line_height: 1.48,
            color: tokens.text_primary,
            align: TextAlign::Left,
            wrap: true,
        };
        let mut spans = Vec::new();
        let mut at = 0;
        for range in inline_quote_ranges(content) {
            if range.start > at {
                spans.push(TextSpan::new(&content[at..range.start], &style));
            }
            let quoted = &content[range.clone()];
            spans.push(TextSpan {
                color: tokens.text_secondary,
                chip: Some(SpanChip {
                    fill: tokens.bg_surface_hover,
                    border: None,
                    radius: 5.0,
                    pad_x: 4.0,
                }),
                cmd_action: Some(
                    roger_core::ChatsAction::JumpToQuote {
                        quote: quoted.to_string(),
                        region: None,
                        decision_id: None,
                        artifact_id: Some(artifact_id.to_string()),
                        heading: None,
                    }
                    .into(),
                ),
                ..TextSpan::new(quoted, &style)
            });
            at = range.end;
        }
        if at < content.len() {
            spans.push(TextSpan::new(&content[at..], &style));
        }
        let body = if spans.len() > 1 || spans.iter().any(|s| s.chip.is_some()) {
            Element::rich_text(RichText::new(&style, spans))
                .with_style(LayoutStyle::default().min_w(0.0).shrink(1.0))
        } else {
            roger_kit::paragraph(content, tokens.size_ui, tokens.text_primary, 1.48)
        };
        let bubble = Element::column(Role::Region)
            .with_style(bubble_style)
            .with_background(tokens.bg_surface_active)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(12.0)
            .child(body);
        wrap = wrap.child(bubble);
    }
    wrap
}

fn receipt(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
    edit: &OrchArtifactSideChatEdit,
) -> Element {
    if ctx.state.is_document_artifact(artifact) {
        return doc_receipt(ctx, artifact, chat, edit);
    }
    let tokens = ctx.tokens;
    let color = if edit.undone {
        tokens.text_muted
    } else {
        tokens.text_primary
    };
    let dot_color = if edit.undone {
        tokens.border_medium
    } else {
        tokens.success
    };
    let bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.025),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.025),
    };
    let mut row = Element::row(Role::Region)
        .with_test_id(format!("artifact-edit-{}", edit.id))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 7.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(
            roger_kit::paragraph(edit.summary.clone(), tokens.size_xs, color, 1.4)
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );
    if chat.status == "open" {
        let text = if edit.undone { "Redo" } else { "Undo" };
        let icon = if edit.undone {
            IconKind::Redo2
        } else {
            IconKind::Undo2
        };
        let btn_id = format!("artifact-edit-{}-toggle", edit.id);
        let hovered = ctx.is_hovered(&btn_id);
        let fg = if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        row = row.child(
            Element::row(Role::Button)
                .with_test_id(btn_id.clone())
                .with_label(format!("{text} edit: {}", edit.summary))
                .with_style(
                    LayoutStyle::row()
                        .h(22.0)
                        .px(8.0)
                        .gap(4.0)
                        .shrink(0.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_radius(tokens.radius_sm)
                .with_action(action(DocumentAction::UndoEdit {
                    artifact_id: artifact.id.clone(),
                    chat_id: chat.id.clone(),
                    edit_id: edit.id.clone(),
                    undone: !edit.undone,
                }))
                .with_focusable(true)
                .with_focused(ctx.is_focused(&btn_id))
                .with_cursor(CursorKind::Pointer)
                .child(Element::icon(icon, fg, 11.0))
                .child(Element::text(
                    text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: tokens.size_xs,
                        weight: FontWeight::Medium,
                        line_height: 14.0 / 11.0,
                        color: fg,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    }
    row
}

fn doc_receipt(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
    edit: &OrchArtifactSideChatEdit,
) -> Element {
    let tokens = ctx.tokens;
    let applied = edit.applied_at.is_some();
    let proposed = !edit.undone && !applied;
    let color = if edit.undone && !applied {
        tokens.text_muted
    } else {
        tokens.text_primary
    };
    let dot_color = if applied {
        tokens.success
    } else if proposed {
        tokens.spark
    } else {
        tokens.border_medium
    };
    let border_color = if applied {
        tokens.success.with_alpha(0.35)
    } else if proposed {
        tokens.spark.with_alpha(0.35)
    } else {
        tokens.border_subtle
    };
    let bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.025),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.025),
    };
    let mut head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(
            roger_kit::paragraph(edit.summary.clone(), tokens.size_xs, color, 1.4)
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );
    if applied {
        head = head.child(badge("Applied", Tone::Success, tokens));
    } else if edit.undone {
        head = head.child(badge("Dismissed", Tone::Muted, tokens));
    }

    let mut card = Element::column(Role::Region)
        .with_test_id(format!("artifact-edit-{}", edit.id))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 9.0))
                .gap(8.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(tokens.radius_md)
        .child(head);

    if !edit.content_edits.is_empty() {
        card = card.children(compact_diff_blocks(ctx, &edit.content_edits));
    }

    if chat.status == "open" {
        let mut actions = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::End),
        );
        if proposed {
            actions = actions
                .child(small_button(
                    ctx,
                    &format!("artifact-edit-{}-dismiss", edit.id),
                    "Dismiss",
                    ButtonVariant::Ghost,
                    None,
                    action(DocumentAction::UndoEdit {
                        artifact_id: artifact.id.clone(),
                        chat_id: chat.id.clone(),
                        edit_id: edit.id.clone(),
                        undone: true,
                    }),
                ))
                .child(small_button(
                    ctx,
                    &format!("artifact-edit-{}-apply", edit.id),
                    "Apply to doc",
                    ButtonVariant::Primary,
                    None,
                    action(DocumentAction::ApplySideChatEdit {
                        artifact_id: artifact.id.clone(),
                        chat_id: chat.id.clone(),
                        edit_id: Some(edit.id.clone()),
                        keep_open: true,
                    }),
                ));
        } else if applied {
            actions = actions.child(small_button(
                ctx,
                &format!("artifact-edit-{}-toggle", edit.id),
                "Undo",
                ButtonVariant::Ghost,
                Some(IconKind::Undo2),
                action(DocumentAction::UndoEdit {
                    artifact_id: artifact.id.clone(),
                    chat_id: chat.id.clone(),
                    edit_id: edit.id.clone(),
                    undone: true,
                }),
            ));
        } else {
            actions = actions.child(small_button(
                ctx,
                &format!("artifact-edit-{}-toggle", edit.id),
                "Restore",
                ButtonVariant::Ghost,
                Some(IconKind::Redo2),
                action(DocumentAction::UndoEdit {
                    artifact_id: artifact.id.clone(),
                    chat_id: chat.id.clone(),
                    edit_id: edit.id.clone(),
                    undone: false,
                }),
            ));
        }
        card = card.child(actions);
    }
    card
}

fn input(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Element {
    let tokens = ctx.tokens;
    let target = StreamTarget::ArtifactSideChat {
        chat_id: chat.id.clone(),
    };
    let field = chat_field(&target);
    let draft = target.key();
    let value = ctx
        .state
        .features
        .chats
        .drafts
        .get(&draft)
        .map_or("", String::as_str);
    let quotes = ctx.state.features.artifacts.documents.quotes.get(&chat.id);
    let mut column = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w_full()
            .shrink(0.0)
            .padding(Edges::new(10.0, 18.0, 8.0, 18.0))
            .gap(6.0),
    );
    for quote in quotes.into_iter().flatten() {
        let name = format_quote_chip_label(quote, QUOTE_CHIP_LABEL_MAX);
        column = column.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                .child(
                    badge(name.clone(), Tone::Accent, tokens)
                        .with_test_id(format!("artifact-quote-chip-{}", quote.id))
                        .with_tooltip("⌘+Click to jump to section")
                        .on_cmd_click(
                            roger_core::ChatsAction::JumpToQuote {
                                quote: quote.text.clone().unwrap_or_else(|| quote.label.clone()),
                                region: None,
                                decision_id: None,
                                artifact_id: Some(artifact.id.clone()),
                                heading: quote.section_heading.clone(),
                            }
                            .into(),
                        ),
                )
                .child(icon_button(
                    ctx,
                    &format!("artifact-quote-remove-{}", quote.id),
                    &format!("Remove quote {name}"),
                    IconKind::X,
                    action(DocumentAction::RemoveQuote {
                        chat_id: chat.id.clone(),
                        quote_id: quote.id.clone(),
                    }),
                )),
        );
    }
    let is_streaming = streaming(ctx, chat);
    let stop = is_streaming.then(|| Stop {
        label: "Stop reply",
        action: UiAction::StopStream(target.clone()),
    });
    let placeholder = if editable(artifact) {
        "Ask a question or refine this artifact…"
    } else {
        "Ask a question about this artifact…"
    };
    let focused = ctx.is_focused(&field);
    let mut box_el = composer(
        ctx,
        &Composer {
            field: &field,
            draft: &draft,
            value,
            placeholder,
            lines: 1..=6,
            submit: action(DocumentAction::SendSideChat {
                artifact_id: artifact.id.clone(),
                chat_id: chat.id.clone(),
            }),
            send_label: "Send",
            stop,
            catch_all: false,
        },
    )
    .with_label(format!("Side chat message for {}", chat.title))
    .with_composer_surface(tokens, focused);
    if is_streaming {
        let stop_id = format!("{}-stop", field.strip_suffix("-input").unwrap_or(&field));
        crate::features::inspector::followup::style_followup_stop(
            &mut box_el,
            &stop_id,
            ctx.is_hovered(&stop_id),
            tokens.danger,
        );
    }
    box_el.style.padding = Edges::xy(9.0, 6.0);
    box_el.style.min_height = roger_layout::Dim::Auto;
    column
        .child(box_el)
        .child(model_row(ctx, task, artifact, chat))
}

fn footer(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    chat: &OrchArtifactSideChat,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let open = chat.status == "open";
    let applied = chat.status == "applied";
    let sent = chat.status == "sent";
    let edits = active_artifact_edit_count(chat);
    let messages = chat.messages.len();
    let shared = chat.sent_to_thread_at.is_some();
    if !(applied || sent || (open && (edits > 0 || messages > 0 || shared))) {
        return None;
    }
    let status = if applied {
        "Applied to artifact".to_string()
    } else if sent || (edits == 0 && shared) {
        "Sent to thread".to_string()
    } else if edits > 0 {
        format!("{edits} live {}", if edits == 1 { "edit" } else { "edits" })
    } else {
        let noun = if messages == 1 { "message" } else { "messages" };
        format!("{messages} {noun}")
    };
    let busy = streaming(ctx, chat);
    let button = |name: &str, text: &str, variant: ButtonVariant, action_: DocumentAction| {
        small_button(
            ctx,
            &format!("artifact-chat-{name}"),
            text,
            variant,
            None,
            action(action_),
        )
        .with_disabled(busy)
    };
    let ids = || (artifact.id.clone(), chat.id.clone());
    let show_green_dot = applied || sent || (edits == 0 && shared);
    let status_el = if show_green_dot {
        Element::row(Role::Region)
            .with_test_id("artifact-chat-state")
            .with_style(
                LayoutStyle::row()
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(1.0),
            )
            .child(status_dot(Tone::Success, 6.0, tokens))
            .child(text_line(status, tokens.size_xs, tokens.text_muted).ellipsis())
    } else {
        text_line(status, tokens.size_xs, tokens.text_muted)
            .with_test_id("artifact-chat-state")
            .ellipsis()
    };
    let mut actions = wrapping_row(6.0);
    if open && (edits > 0 || messages > 0) {
        let (artifact_id, chat_id) = ids();
        actions = actions.child(button(
            "discard",
            "Discard",
            ButtonVariant::Ghost,
            DocumentAction::DiscardSideChat {
                artifact_id,
                chat_id,
            },
        ));
    }
    let can_apply = open && edits > 0 && editable(artifact);
    if messages > 0 && (open || applied) {
        let (artifact_id, chat_id) = ids();
        let variant = if can_apply || applied {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Primary
        };
        actions = actions.child(button(
            "send",
            "Send to thread",
            variant,
            DocumentAction::SideChatToThread {
                artifact_id,
                chat_id,
            },
        ));
    }
    if can_apply {
        let (artifact_id, chat_id) = ids();
        actions = actions.child(button(
            "apply",
            "Apply to artifact",
            ButtonVariant::Primary,
            DocumentAction::ApplySideChat {
                artifact_id,
                chat_id,
            },
        ));
    }
    if applied || sent {
        actions = actions.child(small_button(
            ctx,
            "artifact-chat-close-tab",
            "Close tab",
            ButtonVariant::Secondary,
            None,
            action(DocumentAction::CloseSideChat(artifact.id.clone())),
        ));
    }
    let base_style = side_chat_footer_style();
    let mut row = split_wrapping_row(8.0).child(status_el).child(actions);
    row.style.padding = base_style.padding;
    row.style.min_height = base_style.min_height;
    row.style.flex_shrink = 0.0;
    Some(row)
}
