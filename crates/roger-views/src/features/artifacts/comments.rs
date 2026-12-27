use super::attachments::attachment_strip;
use super::editing::{action, bar_button, mode, BarButtonTone};
use crate::features::cards::note_composer_with_submit;
use crate::features::composer::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CommentFilter, CursorKind, DocMode, DocumentAction, Edges, FontKind, FontWeight,
    IconKind, Role, SubmitKey, TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_kit::{label, scroll_area};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchArtifactAnnotation};
use roger_state::features::artifacts::documents::{
    comment_edit_draft, note_draft_key, note_input_id, COMMENT_EDIT_FIELD,
};
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};

const RAIL_WIDTH: f32 = 296.0;

fn amber(theme: ThemeMode) -> Color {
    match theme {
        ThemeMode::Dark => Color::rgb(217.0 / 255.0, 155.0 / 255.0, 82.0 / 255.0),
        ThemeMode::Light => Color::rgb(158.0 / 255.0, 101.0 / 255.0, 29.0 / 255.0),
    }
}

fn mix_color(base: Color, tint: Color, weight: f32) -> Color {
    let inv = 1.0 - weight;
    Color::rgba(
        base.r * inv + tint.r * weight,
        base.g * inv + tint.g * weight,
        base.b * inv + tint.b * weight,
        base.a,
    )
}

fn close_rail_button(ctx: &RenderCtx<'_>, artifact_id: &str) -> Element {
    let tokens = ctx.tokens;
    let id = "comments-close";
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Close annotations rail")
        .with_tooltip("Close annotations")
        .with_style(
            LayoutStyle::row()
                .w(24.0)
                .h(24.0)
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
        .with_action(action(DocumentAction::ToggleComments(
            artifact_id.to_string(),
        )))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::X, fg, 13.0));
    if focused {
        el = el.with_border(Border::new(1.0, tokens.focus_ring));
    }
    el
}

fn card_icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    tip: &str,
    icon: IconKind,
    danger: bool,
    act: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let fg = if hovered {
        if danger {
            tokens.danger
        } else {
            tokens.text_primary
        }
    } else {
        tokens.text_muted
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_tooltip(tip)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_active
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_sm)
        .with_action(act)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 11.0));
    if focused {
        el = el.with_border(Border::new(1.0, tokens.focus_ring));
    }
    el
}

fn mini_btn(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    primary: bool,
    disabled: bool,
    act: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let (bg, border, fg) = if primary {
        (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            tokens.border_subtle,
            tokens.text_primary,
        )
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(
            1.0,
            if focused { tokens.focus_ring } else { border },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(act)
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .child(label(text, tokens.size_xs, FontWeight::Regular, fg));
    if disabled {
        el = el.with_effects(0.5, 0.0, 0.0);
    }
    el
}

pub fn toggle(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let open = ctx.state.open_comment_count(&artifact.id);
    let shown = ctx.state.comments_shown(&artifact.id);
    let text = if open > 0 {
        format!("Comments ({open})")
    } else {
        "Comments".to_string()
    };
    bar_button(
        ctx,
        "artifact-comments",
        text,
        Some(IconKind::MessageSquareText),
        if shown {
            BarButtonTone::Active
        } else {
            BarButtonTone::Default
        },
        false,
        action(DocumentAction::ToggleComments(artifact.id.clone())),
    )
    .with_checked(Some(shown))
}

pub fn rail(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let documents = &ctx.state.features.artifacts.documents;
    let comments = ctx.state.comments_of(&artifact.id);
    let count = |status: &str| comments.iter().filter(|c| c.status == status).count();
    let filter = documents.comment_filter;
    let count_pill = Element::row(Role::Badge)
        .with_label(count("open").to_string())
        .with_style(
            LayoutStyle::row()
                .min_w(18.0)
                .h(18.0)
                .px(5.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(tokens.bg_surface_active)
        .with_radius(999.0)
        .child(Element::text(
            count("open").to_string(),
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.0,
                color: tokens.text_secondary,
                align: TextAlign::Center,
                wrap: false,
            },
        ));
    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(39.0)
                .shrink(0.0)
                .padding(Edges::new(0.0, 10.0, 0.0, 12.0))
                .gap(6.0)
                .align(Align::Center),
        )
        .child(Element::icon(
            IconKind::MessageSquareText,
            tokens.text_strong,
            13.0,
        ))
        .child(
            label(
                "Annotations",
                tokens.size_xs,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .with_letter_spacing_em(-0.01),
        )
        .child(count_pill)
        .child(roger_kit::spacer())
        .child(close_rail_button(ctx, &artifact.id));
    let filters = [
        (
            CommentFilter::Open,
            "open",
            format!("Open ({})", count("open")),
        ),
        (
            CommentFilter::Sent,
            "sent",
            format!("Sent ({})", count("sent")),
        ),
        (
            CommentFilter::Resolved,
            "resolved",
            format!("Done ({})", count("resolved")),
        ),
        (CommentFilter::All, "all", "All".to_string()),
    ];
    let mut tabs = Element::row(Role::TabList)
        .with_label("Filter annotations")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(8.0, 6.0))
                .gap(2.0)
                .align(Align::Center),
        )
        .arrow_navigation(true);
    for (target, name, text) in filters {
        let selected = filter == target;
        let id = format!("comments-filter-{name}");
        let hovered = ctx.is_hovered(&id);
        let focused = ctx.is_focused(&id);
        let bg = if selected {
            tokens.bg_surface_active
        } else if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        };
        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let mut tab = Element::row(Role::Tab)
            .with_test_id(id)
            .with_label(text.clone())
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .h(24.0)
                    .px(4.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_background(bg)
            .with_radius(tokens.radius_sm)
            .with_action(action(DocumentAction::FilterComments(target)))
            .with_selected(selected)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .child(label(text, tokens.size_xs, FontWeight::Medium, fg));
        if focused {
            tab = tab.with_border(Border::new(1.0, tokens.focus_ring));
        }
        tabs = tabs.child(tab);
    }
    let shown: Vec<&OrchArtifactAnnotation> = comments
        .iter()
        .filter(|comment| match filter {
            CommentFilter::Open => comment.status == "open",
            CommentFilter::Sent => comment.status == "sent",
            CommentFilter::Resolved => comment.status == "resolved",
            CommentFilter::All => true,
        })
        .collect();
    let mut list = scroll_area(ctx.ui, "comments-list", tokens);
    list.style.flex_grow = 1.0;
    list.style.gap = 6.0;
    list.style.padding = Edges::all(8.0);
    let pin_numbers: std::collections::HashMap<&str, usize> = comments
        .iter()
        .filter(|comment| comment.status != "resolved")
        .enumerate()
        .map(|(index, comment)| (comment.id.as_str(), index + 1))
        .collect();
    if shown.is_empty() {
        let empty = match filter {
            CommentFilter::Open => "No open annotations yet.",
            CommentFilter::Sent => "No annotations sent to the thread yet.",
            CommentFilter::Resolved => "No resolved annotations.",
            CommentFilter::All => "No annotations on this artifact yet.",
        };
        list = list.child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(10.0, 20.0))
                        .align(Align::Center),
                )
                .child(
                    Element::text(
                        empty,
                        TextStyle {
                            font: FontKind::Sans,
                            size: tokens.size_xs,
                            weight: FontWeight::Regular,
                            line_height: 1.5,
                            color: tokens.text_muted,
                            align: TextAlign::Center,
                            wrap: true,
                        },
                    )
                    .with_test_id("comments-empty"),
                ),
        );
    } else {
        list = list.children(
            shown
                .into_iter()
                .map(|comment| card(ctx, artifact, comment, pin_numbers.get(comment.id.as_str()).copied())),
        );
    }
    let mut inner = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .child(head)
        .child(roger_kit::divider(tokens))
        .child(tabs)
        .child(roger_kit::divider(tokens));
    if roger_state::logic::threads::design_canvas::is_design_kind(&artifact.kind) {
        let annotate = ctx
            .state
            .design_view(&artifact.id)
            .is_some_and(|view| view.annotate);
        let hint_color = if annotate {
            amber(tokens.theme)
        } else {
            tokens.text_muted
        };
        let hint_bg = if annotate {
            hint_color.with_alpha(0.10)
        } else {
            tokens.bg_surface
        };
        let text = if annotate {
            "Click any element in the prototype to drop a numbered pin."
        } else {
            "Switch to Annotate mode to drop spatial pins directly on elements."
        };
        let hint = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(12.0, 7.0)),
            )
            .with_background(hint_bg)
            .child(roger_kit::paragraph(text, tokens.size_xs, hint_color, 1.4));
        inner = inner.child(hint).child(roger_kit::divider(tokens));
    } else if ctx.state.is_markdown_artifact(&artifact.id) && mode(ctx, artifact) == DocMode::Read {
        let hint_color = amber(tokens.theme);
        let hint = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(12.0, 7.0)),
            )
            .with_background(hint_color.with_alpha(0.10))
            .child(roger_kit::paragraph(
                "Select any passage in Read mode to attach an inline comment.",
                tokens.size_xs,
                hint_color,
                1.4,
            ));
        inner = inner.child(hint).child(roger_kit::divider(tokens));
    }
    inner = inner
        .child(list)
        .child(roger_kit::divider(tokens))
        .child(footer(ctx, artifact, count("open")));
    let left_border = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);
    Element::row(Role::Region)
        .with_test_id("comments-rail")
        .with_label(format!("Annotations for {}", artifact.title))
        .with_style(
            LayoutStyle::row()
                .w(RAIL_WIDTH)
                .h_full()
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(left_border)
        .child(inner)
}

fn target(comment: &OrchArtifactAnnotation) -> String {
    let text = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
    let mut parts = Vec::new();
    if comment.kind == "pin" {
        parts.extend(text(&comment.variant_id).filter(|v| v != "default"));
        let element = text(&comment.element_label).or_else(|| text(&comment.selector));
        parts.push(element.unwrap_or_else(|| "Canvas pin".to_string()));
    } else {
        parts.extend(text(&comment.heading).map(|heading| format!("§ {heading}")));
        match (comment.line_start, comment.line_end) {
            (Some(start), Some(end)) if end != start => parts.push(format!("L{start}-{end}")),
            (Some(start), _) => parts.push(format!("L{start}")),
            _ => {}
        }
        if parts.is_empty() {
            parts.push("Document note".to_string());
        }
    }
    parts.join(" · ")
}

fn card(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    comment: &OrchArtifactAnnotation,
    pin_number: Option<usize>,
) -> Element {
    let tokens = ctx.tokens;
    let documents = &ctx.state.features.artifacts.documents;
    let id = &comment.id;
    let test_id = format!("comment-{id}");
    let selected = documents.selected_comment.as_deref() == Some(id);
    let editing = documents.editing_comment.as_deref() == Some(id);
    let age = format_relative_time(
        &comment.created_at,
        ctx.state.now_ms,
        ctx.state.utc_offset_minutes,
    );
    let mut head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center));
    if comment.kind == "pin" {
        if let Some(number) = pin_number {
            let sent = comment.status == "sent";
            let (pin_bg, pin_fg) = if sent {
                (tokens.accent_color, tokens.text_on_accent)
            } else {
                (
                    amber(tokens.theme),
                    Color::rgb(20.0 / 255.0, 18.0 / 255.0, 16.0 / 255.0),
                )
            };
            head = head.child(
                Element::row(Role::Badge)
                    .with_label(format!("Pin {number}"))
                    .with_style(
                        LayoutStyle::row()
                            .w(18.0)
                            .h(18.0)
                            .shrink(0.0)
                            .align(Align::Center)
                            .justify(Justify::Center),
                    )
                    .with_background(pin_bg)
                    .with_radius(9.0)
                    .child(label(number.to_string(), 10.0, FontWeight::Bold, pin_fg)),
            );
        } else {
            head = head.child(Element::icon(IconKind::MapPin, tokens.text_muted, 12.0));
        }
    }
    let head = head
        .child(Element::text(
            target(comment),
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_2xs,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_secondary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(roger_kit::spacer())
        .child(
            Element::text(
                age,
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_tooltip(format_full_timestamp(
                &comment.created_at,
                ctx.state.utc_offset_minutes,
            )),
        );
    let accent = amber(tokens.theme);
    let edit_draft = comment_edit_draft(id);
    let edit_surface = format!("files:{edit_draft}");
    let hovered = ctx.is_hovered(&test_id)
        || (editing
            && (ctx.is_hovered("comment-edit-box")
                || ctx.is_hovered(COMMENT_EDIT_FIELD)
                || ctx.is_hovered(&edit_surface)
                || ctx.is_hovered(&format!("tray-{edit_draft}"))));
    let border = if selected {
        accent
    } else if ctx.is_focused(&test_id) {
        tokens.focus_ring
    } else if hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let bg = if selected {
        mix_color(tokens.bg_surface, accent, 0.08)
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let mut card = Element::column(Role::ListItem)
        .with_test_id(test_id)
        .with_label(target(comment))
        .with_value(comment.body.clone())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 9.0))
                .gap(6.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .with_selected(selected)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(action(DocumentAction::SelectComment {
            artifact_id: artifact.id.clone(),
            annotation_id: id.clone(),
        }))
        .child(head);
    if let Some(quote) = comment.quote.as_deref().filter(|q| !q.is_empty()) {
        card = card.child(quoted(
            ctx,
            &artifact.id,
            quote,
            comment.heading.as_deref(),
        ));
    }
    if editing {
        card = card.child(edit_box(ctx, id));
    } else {
        if !comment.body.is_empty() {
            card = card.child(roger_kit::paragraph(
                comment.body.clone(),
                tokens.size_xs,
                tokens.text_primary,
                1.45,
            ));
        }
        card = card.children(attachment_strip(ctx, &test_id_of(id), &comment.attachments));
    }
    let mut card = card.child(card_foot(ctx, artifact, comment, editing));
    if comment.status == "resolved" {
        card = card.with_effects(0.65, 0.0, 0.0);
    }
    card
}

fn test_id_of(comment_id: &str) -> String {
    format!("comment-{comment_id}-file")
}

pub fn quoted(
    ctx: &RenderCtx<'_>,
    artifact_id: &str,
    quote: &str,
    heading: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_tooltip("⌘+Click to jump to section")
        .on_cmd_click(
            roger_core::ChatsAction::JumpToQuote {
                quote: quote.to_string(),
                region: None,
                decision_id: None,
                artifact_id: Some(artifact_id.to_string()),
                heading: heading.map(str::to_string),
            }
            .into(),
        )
        .with_style(LayoutStyle::column().w_full().padding(Edges::xy(8.0, 5.0)))
        .with_background(tokens.bg_chat)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(roger_kit::paragraph(
            quote,
            tokens.size_xs,
            tokens.text_secondary,
            1.4,
        ))
}

fn card_foot(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    comment: &OrchArtifactAnnotation,
    editing: bool,
) -> Element {
    let tokens = ctx.tokens;
    let id = &comment.id;
    let (status, status_color) = match comment.status.as_str() {
        "sent" => ("Sent", tokens.accent_text),
        "resolved" => ("Resolved", tokens.success),
        _ => ("Open", amber(tokens.theme)),
    };
    let mut acts = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(2.0).align(Align::Center).shrink(0.0));
    let quote_text = comment
        .quote
        .clone()
        .filter(|q| !q.is_empty())
        .unwrap_or_else(|| comment.body.clone());
    if !quote_text.is_empty() {
        acts = acts.child(card_icon_button(
            ctx,
            &format!("comment-{id}-quote-side-chat"),
            "Quote in side chat",
            "Quote in side chat",
            IconKind::MessageSquare,
            false,
            action(DocumentAction::DiscussPassage {
                artifact_id: artifact.id.clone(),
                text: quote_text,
                heading: comment.heading.clone(),
            }),
        ));
    }
    if !editing {
        acts = acts.child(card_icon_button(
            ctx,
            &format!("comment-{id}-edit"),
            "Edit annotation",
            "Edit",
            IconKind::Edit,
            false,
            action(DocumentAction::EditComment(id.clone())),
        ));
        let resolved = comment.status == "resolved";
        let next = if resolved { "open" } else { "resolved" };
        let set = DocumentAction::SetCommentStatus {
            annotation_id: id.clone(),
            status: next.to_string(),
        };
        acts = acts.child(if resolved {
            card_icon_button(
                ctx,
                &format!("comment-{id}-reopen"),
                "Reopen annotation",
                "Reopen",
                IconKind::RotateCcw,
                false,
                action(set),
            )
        } else {
            card_icon_button(
                ctx,
                &format!("comment-{id}-resolve"),
                "Mark annotation resolved",
                "Resolve",
                IconKind::Check,
                false,
                action(set),
            )
        });
    }
    acts = acts.child(card_icon_button(
        ctx,
        &format!("comment-{id}-delete"),
        "Delete annotation",
        "Delete",
        IconKind::Trash2,
        true,
        action(DocumentAction::DeleteComment(id.clone())),
    ));
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(label(status, tokens.size_2xs, FontWeight::Medium, status_color))
        .child(roger_kit::spacer())
        .child(acts)
}

fn edit_box(ctx: &RenderCtx<'_>, comment_id: &str) -> Element {
    let draft = comment_edit_draft(comment_id);
    let value = ctx.state.field_text(COMMENT_EDIT_FIELD);
    let has_files = !ctx.state.ready_attachments(&draft).is_empty();
    let uploading = ctx.state.is_uploading(&draft);
    let can_save = !uploading && (!value.trim().is_empty() || has_files);
    let props = Composer {
        field: COMMENT_EDIT_FIELD,
        draft: &draft,
        value,
        placeholder: "",
        lines: 1..=7,
        submit: action(DocumentAction::SaveComment),
        send_label: "Save",
        stop: None,
        catch_all: false,
    };
    let composer_el = note_composer_with_submit(ctx, &props, false, Some(SubmitKey::CmdEnter))
        .with_label("Edit annotation")
        .on_escape(action(DocumentAction::CancelCommentEdit));
    let buttons = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Center))
        .child(roger_kit::spacer())
        .child(mini_btn(
            ctx,
            "comment-edit-cancel",
            "Cancel",
            false,
            false,
            action(DocumentAction::CancelCommentEdit),
        ))
        .child(mini_btn(
            ctx,
            "comment-edit-save",
            "Save",
            true,
            !can_save,
            action(DocumentAction::SaveComment),
        ));
    Element::column(Role::Region)
        .with_test_id("comment-edit-box")
        .with_style(LayoutStyle::column().w_full().gap(6.0))
        .child(composer_el)
        .child(buttons)
}

pub fn framed(ctx: &RenderCtx<'_>, field: Element, id: &str) -> Element {
    let tokens = ctx.tokens;
    let border = if ctx.is_focused(id) {
        tokens.accent_border
    } else {
        tokens.border_medium
    };
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().p(6.0))
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(field)
}

fn footer(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, open: usize) -> Element {
    let tokens = ctx.tokens;
    let id = &artifact.id;
    let field = note_input_id(id);
    let draft = note_draft_key(id);
    let value = ctx.state.field_text(&field);
    let placeholder = "Add a note for this artifact…";
    let add = action(DocumentAction::AddComment(id.clone()));
    let props = Composer {
        field: &field,
        draft: &draft,
        value,
        placeholder,
        lines: 1..=7,
        submit: add.clone(),
        send_label: "Add note",
        stop: None,
        catch_all: false,
    };
    let note_el = note_composer_with_submit(ctx, &props, false, Some(SubmitKey::CmdEnter))
        .with_label("New annotation note");
    let has_files = !ctx.state.ready_attachments(&draft).is_empty();
    let uploading = ctx.state.is_uploading(&draft);
    let empty = value.trim().is_empty() && !has_files;
    let adding = ctx.state.is_adding_comment(id);
    let add_id = "comment-add";
    let add_disabled = empty || adding || uploading;
    let add_hovered = !add_disabled && ctx.is_hovered(add_id);
    let mut add_btn = Element::row(Role::Button)
        .with_test_id(add_id)
        .with_label(if adding { "Adding…" } else { "Add note" })
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if add_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_sm)
        .with_action(add)
        .with_disabled(add_disabled)
        .with_focusable(true)
        .with_focused(ctx.is_focused(add_id))
        .with_cursor(if add_disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .child(label(
            if adding { "Adding…" } else { "Add note" },
            tokens.size_xs,
            FontWeight::Medium,
            tokens.text_primary,
        ));
    if add_disabled {
        add_btn = add_btn.with_effects(0.5, 0.0, 0.0);
    }
    let buttons = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(roger_kit::spacer())
        .child(add_btn);
    let composer_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
        .child(note_el)
        .child(buttons);
    let sending = ctx.state.is_sending_comments(id);
    let text = match (sending, open) {
        (true, _) => "Sending…".to_string(),
        (false, 0) => "No open annotations to send".to_string(),
        (false, 1) => "Send 1 annotation to thread".to_string(),
        (false, open) => format!("Send {open} annotations to thread"),
    };
    let disabled = sending || open == 0;
    let send_hovered = !disabled && ctx.is_hovered("comments-send");
    let cta_bg = amber(tokens.theme);
    let cta_fg = Color::rgb(20.0 / 255.0, 18.0 / 255.0, 16.0 / 255.0);
    let mut send = Element::row(Role::Button)
        .with_test_id("comments-send")
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .px(10.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(cta_bg)
        .with_radius(tokens.radius_sm)
        .with_action(action(DocumentAction::SendComments(id.clone())))
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(ctx.is_focused("comments-send"))
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .child(Element::icon(IconKind::Send, cta_fg, 12.0))
        .child(label(text, tokens.size_xs, FontWeight::SemiBold, cta_fg));
    if disabled {
        send = send.with_effects(0.42, 0.0, 0.0);
    } else if send_hovered {
        send = send.with_effects(0.92, 0.0, 0.0);
    }
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).p(10.0).gap(8.0))
        .child(composer_col)
        .child(send)
}
