use super::editing::{action, mode};
use super::files::attachments;
use crate::features::composer::{attach_button, surface_id, tray, Composer};
use crate::features::widgets::{icon_button, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CommentFilter, CursorKind, DocMode, DocumentAction, Edges, FontWeight, IconKind, Role,
    SubmitKey, UiAction,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{badge, label, scroll_area, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchArtifactAnnotation};
use roger_state::features::artifacts::documents::{
    note_draft_key, note_input_id, COMMENT_EDIT_FIELD,
};
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};

const RAIL_WIDTH: f32 = 296.0;

pub fn toggle(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let open = ctx.state.open_comment_count(&artifact.id);
    let shown = ctx.state.comments_shown(&artifact.id);
    let text = if open > 0 {
        format!("Comments ({open})")
    } else {
        "Comments".to_string()
    };
    small_button(
        ctx,
        "artifact-comments",
        text,
        if shown {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        },
        Some(IconKind::MessageSquare),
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
    let head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(36.0)
                .shrink(0.0)
                .px(10.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .child(label(
            "Annotations",
            tokens.size_sm,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(badge(count("open").to_string(), Tone::Neutral, tokens))
        .child(roger_kit::spacer())
        .child(icon_button(
            ctx,
            "comments-close",
            "Close annotations rail",
            IconKind::X,
            action(DocumentAction::ToggleComments(artifact.id.clone())),
        ));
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
                .px(8.0)
                .gap(2.0)
                .align(Align::Center),
        )
        .arrow_navigation(true);
    for (target, name, text) in filters {
        let selected = filter == target;
        tabs = tabs.child(
            small_button(
                ctx,
                &format!("comments-filter-{name}"),
                text,
                if selected {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                },
                None,
                action(DocumentAction::FilterComments(target)),
            )
            .with_role(Role::Tab)
            .with_selected(selected),
        );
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
    if shown.is_empty() {
        let empty = match filter {
            CommentFilter::Open => "No open annotations yet.",
            CommentFilter::Sent => "No annotations sent to the thread yet.",
            CommentFilter::Resolved => "No resolved annotations.",
            CommentFilter::All => "No annotations on this artifact yet.",
        };
        list = list.child(
            wrapped(empty, tokens.size_sm, tokens.text_muted).with_test_id("comments-empty"),
        );
    } else {
        list = list.children(
            shown
                .into_iter()
                .map(|comment| card(ctx, artifact, comment)),
        );
    }
    let mut rail = Element::column(Role::Region)
        .with_test_id("comments-rail")
        .with_label(format!("Annotations for {}", artifact.title))
        .with_style(
            LayoutStyle::column()
                .w(RAIL_WIDTH)
                .h_full()
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(head)
        .child(tabs);
    if ctx.state.is_markdown_artifact(&artifact.id) && mode(ctx, artifact) == DocMode::Read {
        rail = rail.child(inset(wrapped(
            "Select any passage in Read mode to attach an inline comment.",
            tokens.size_xs,
            tokens.text_muted,
        )));
    }
    rail.child(list).child(footer(ctx, artifact, count("open")))
}

fn inset(child: Element) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(10.0, 4.0)),
        )
        .child(child)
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

fn card(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, comment: &OrchArtifactAnnotation) -> Element {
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
    let head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(text_line(
            target(comment),
            tokens.size_xs,
            tokens.text_secondary,
        ))
        .child(roger_kit::spacer())
        .child(
            text_line(age, tokens.size_xs, tokens.text_muted).with_tooltip(format_full_timestamp(
                &comment.created_at,
                ctx.state.utc_offset_minutes,
            )),
        );
    let border = if selected {
        tokens.accent_border
    } else if ctx.is_focused(&test_id) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    let mut card = Element::column(Role::ListItem)
        .with_test_id(test_id)
        .with_label(target(comment))
        .with_value(comment.body.clone())
        .with_style(LayoutStyle::column().w_full().shrink(0.0).p(8.0).gap(6.0))
        .with_background(if selected {
            tokens.accent_soft
        } else {
            tokens.bg_chat
        })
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
        card = card.child(quoted(ctx, quote));
    }
    if editing {
        card = card.child(edit_box(ctx));
    } else {
        if !comment.body.is_empty() {
            card = card.child(wrapped(
                comment.body.clone(),
                tokens.size_sm,
                tokens.text_primary,
            ));
        }
        card = card.children(attachments(ctx, &test_id_of(id), &comment.attachments));
    }
    card.child(card_foot(ctx, comment, editing))
}

fn test_id_of(comment_id: &str) -> String {
    format!("comment-{comment_id}-file")
}

pub fn quoted(ctx: &RenderCtx<'_>, quote: &str) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().padding(Edges::xy(8.0, 4.0)))
        .with_background(tokens.bg_surface_hover)
        .with_radius(tokens.radius_sm)
        .child(wrapped(
            format!("“{quote}”"),
            tokens.size_xs,
            tokens.text_secondary,
        ))
}

fn card_foot(ctx: &RenderCtx<'_>, comment: &OrchArtifactAnnotation, editing: bool) -> Element {
    let id = &comment.id;
    let (status, tone) = match comment.status.as_str() {
        "sent" => ("Sent", Tone::Accent),
        "resolved" => ("Resolved", Tone::Muted),
        _ => ("Open", Tone::Warning),
    };
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(2.0).align(Align::Center))
        .child(badge(status, tone, ctx.tokens))
        .child(roger_kit::spacer());
    let button = |name: &str, text: &str, icon: IconKind, action: UiAction| {
        icon_button(ctx, &format!("comment-{id}-{name}"), text, icon, action)
    };
    if !editing {
        row = row.child(button(
            "edit",
            "Edit annotation",
            IconKind::Edit,
            action(DocumentAction::EditComment(id.clone())),
        ));
        let resolved = comment.status == "resolved";
        let next = if resolved { "open" } else { "resolved" };
        let set = DocumentAction::SetCommentStatus {
            annotation_id: id.clone(),
            status: next.to_string(),
        };
        row = row.child(if resolved {
            button(
                "reopen",
                "Reopen annotation",
                IconKind::RotateCcw,
                action(set),
            )
        } else {
            button(
                "resolve",
                "Mark annotation resolved",
                IconKind::Check,
                action(set),
            )
        });
    }
    row.child(button(
        "delete",
        "Delete annotation",
        IconKind::X,
        action(DocumentAction::DeleteComment(id.clone())),
    ))
}

fn edit_box(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let value = ctx.state.field_text(COMMENT_EDIT_FIELD);
    let field = text_field(
        ctx.ui,
        COMMENT_EDIT_FIELD,
        FieldProps {
            value: Some(value),
            size: tokens.size_sm,
            lines: 2..=8,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(action(DocumentAction::SaveComment)),
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Edit annotation");
    let buttons = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(roger_kit::spacer())
        .child(small_button(
            ctx,
            "comment-edit-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            action(DocumentAction::CancelCommentEdit),
        ))
        .child(
            small_button(
                ctx,
                "comment-edit-save",
                "Save",
                ButtonVariant::Primary,
                None,
                action(DocumentAction::SaveComment),
            )
            .with_disabled(value.trim().is_empty()),
        );
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0))
        .child(framed(ctx, field, COMMENT_EDIT_FIELD))
        .child(buttons)
}

fn framed(ctx: &RenderCtx<'_>, field: Element, id: &str) -> Element {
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
    let documents = &ctx.state.features.artifacts.documents;
    let id = &artifact.id;
    let quote = documents.quote.as_ref().filter(|q| q.artifact_id == *id);
    let field = note_input_id(id);
    let draft = note_draft_key(id);
    let value = ctx.state.field_text(&field);
    let placeholder = if quote.is_some() {
        "Write your comment on this passage…"
    } else {
        "Add a note for this artifact…"
    };
    let add = action(DocumentAction::AddComment(id.clone()));
    let props = Composer {
        field: &field,
        draft: &draft,
        value,
        placeholder,
        lines: 2..=6,
        submit: add.clone(),
        send_label: "Add note",
        stop: None,
        catch_all: false,
    };
    let editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(value),
            placeholder,
            size: tokens.size_sm,
            lines: 2..=6,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(add.clone()),
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label(if quote.is_some() {
        "Write your comment on this passage…"
    } else {
        "New annotation note"
    });
    let has_files = ctx.state.features.composer.extras.contains_key(&draft);
    let empty = value.trim().is_empty() && !has_files;
    let adding = ctx.state.is_adding_comment(id);
    let mut note = Element::column(Role::Region)
        .with_test_id(surface_id(&props))
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
        .accepts_files();
    if let Some(quote) = quote {
        note = note.child(quoted(ctx, &quote.quote));
    }
    note = note
        .children(tray(ctx, &draft))
        .child(framed(ctx, editor, &field));
    let mut buttons = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(attach_button(ctx, &props))
        .child(roger_kit::spacer());
    if quote.is_some() {
        buttons = buttons.child(small_button(
            ctx,
            "comment-quote-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            action(DocumentAction::CancelQuote),
        ));
    }
    let text = match (adding, quote.is_some()) {
        (true, _) => "Adding…",
        (false, true) => "Add comment",
        (false, false) => "Add note",
    };
    buttons = buttons.child(
        small_button(
            ctx,
            "comment-add",
            text,
            ButtonVariant::Secondary,
            None,
            add,
        )
        .with_disabled(empty || adding),
    );
    let sending = ctx.state.is_sending_comments(id);
    let text = match (sending, open) {
        (true, _) => "Sending…".to_string(),
        (false, 0) => "No open annotations to send".to_string(),
        (false, 1) => "Send 1 annotation to thread".to_string(),
        (false, open) => format!("Send {open} annotations to thread"),
    };
    let mut send = small_button(
        ctx,
        "comments-send",
        text,
        if open > 0 && !sending {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Ghost
        },
        Some(IconKind::Send),
        action(DocumentAction::SendComments(id.clone())),
    )
    .with_disabled(sending || open == 0);
    send.style.width = roger_layout::Dim::Percent(100.0);
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).p(8.0).gap(8.0))
        .child(note.child(buttons))
        .child(send)
}
