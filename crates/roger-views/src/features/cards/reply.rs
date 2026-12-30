use super::artifacts::artifact_display_icon;
use super::note::box_composer;
use super::shell::{
    body, head_with_controls, markdown, prose, row, runnable_markdown, CardButton,
};
use crate::features::composer::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, DocumentsAction, Edges, FontWeight,
    IconKind, InspectorAction, MdEvent, PixelSpriteKind, Role, Selectable, UiAction,
};
use roger_kit::{divider, label, split_wrapping_row, stick_to_end, wrapping_row, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::StatusRefTone;
use roger_state::features::cards::reply::{reply_draft_key, reply_field};
use roger_state::features::composer::{DraftExtras, UploadState};
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::threads::thread_context::{
    extract_thread_preview, ReplyCard, ReplyTurnEntry, ThreadContextOptions,
};
use roger_state::DeckCard;

fn asked(ctx: &RenderCtx<'_>, key: &str, prompt: &str) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .justify(Justify::End)
                .shrink(0.0),
        )
        .child(
            Element::column(Role::Region)
                .with_label("Your message")
                .with_value(prompt.to_string())
                .with_style(
                    LayoutStyle::column()
                        .max_w(520.0)
                        .px(12.0)
                        .py(8.0)
                        .shrink(1.0),
                )
                .with_background(tokens.bg_surface_active)
                .with_radius(12.0)
                .child(
                    prose(prompt, 13.0, FontWeight::Regular, tokens.text_primary).with_selectable(
                        Selectable {
                            key: format!("reply-prompt:{key}"),
                            brk: BlockBreak::Paragraph,
                            ..Selectable::default()
                        },
                    ),
                ),
        )
}

fn answered(ctx: &RenderCtx<'_>, turn: &ReplyTurnEntry) -> Element {
    let mut section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0));
    if !turn.prompt_text.trim().is_empty() {
        section = section.child(asked(ctx, &turn.id, &turn.prompt_text));
    }
    section = section.child(runnable_markdown(
        ctx,
        &format!("reply-{}", turn.id),
        &turn.reply_content,
        None,
    ));
    for artifact in turn
        .artifact_ids
        .iter()
        .filter_map(|id| ctx.state.artifacts.iter().find(|a| a.id == *id))
    {
        let id = format!("reply-artifact-{}", artifact.id);
        section = section.child(
            row().child(
                CardButton::new(
                    &id,
                    artifact.title.as_str(),
                    UiAction::from(InspectorAction::ShowArtifact(artifact.id.clone())),
                )
                .icon(artifact_display_icon(artifact))
                .build(ctx),
            ),
        );
    }
    section
}

fn chip_dot_color(ctx: &RenderCtx<'_>, tone: StatusRefTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        StatusRefTone::Live => tokens.accent_text,
        StatusRefTone::Done => tokens.success,
        StatusRefTone::Warn => tokens.warning,
        StatusRefTone::Fail => tokens.danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => tokens.text_muted,
    }
}

fn clip_chip_title(title: &str) -> String {
    match title.char_indices().nth(28) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_string(),
    }
}

fn chips(ctx: &RenderCtx<'_>, card: &ReplyCard) -> Vec<Element> {
    let tokens = ctx.tokens;
    let options = ThreadContextOptions::default();
    card.attached_threads
        .iter()
        .map(|item| {
            let task = ctx.state.task_by_id(&item.ref_id);
            let preview = extract_thread_preview(item, task, &options);
            let id = format!("reply-thread-{}", preview.task_id);
            let hovered = ctx.is_hovered(&id);
            let dot_color = chip_dot_color(ctx, preview.status_tone);
            Element::row(Role::Button)
                .with_test_id(&id)
                .with_label(preview.title.clone())
                .with_tooltip(format!("Inspect {}", preview.title))
                .with_action(UiAction::OpenThreadCard(preview.task_id.clone()))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_chat
                })
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(999.0)
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                        .with_background(dot_color)
                        .with_radius(3.0),
                )
                .child(label(
                    clip_chip_title(&preview.title),
                    11.0,
                    FontWeight::Regular,
                    if hovered {
                        tokens.text_strong
                    } else {
                        tokens.text_secondary
                    },
                ))
                .child(Element::icon(IconKind::ArrowUpRight, tokens.text_muted, 10.0))
        })
        .collect()
}

fn copy_button(ctx: &RenderCtx<'_>, card: &ReplyCard) -> Option<Element> {
    let reply = card.turns.last()?.reply_content.trim();
    if reply.is_empty() {
        return None;
    }
    let document = format!("reply-copy-{}", card.id);
    let copied = ctx
        .state
        .features
        .documents
        .view(&document)
        .copied
        .is_some();
    Some(
        CardButton::new(
            "reply-copy",
            if copied { "Copied" } else { "Copy" },
            UiAction::from(DocumentsAction::Event {
                document: document.clone(),
                task_id: None,
                chat_id: None,
                event: MdEvent::CopyCode {
                    block: document,
                    code: reply.to_string(),
                },
            }),
        )
        .variant(ButtonVariant::Ghost)
        .icon(if copied {
            IconKind::Check
        } else {
            IconKind::Copy
        })
        .build(ctx)
        .with_label("Copy reply"),
    )
}

pub fn build_reply_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let reply = card.id.strip_prefix("reply:").and_then(|id| {
        let cards = &ctx.state.features.cards.reply_cards;
        cards.iter().find(|reply| reply.id == id)
    });
    let Some(reply) = reply else {
        return base;
    };
    let pending = ctx.state.pending_reply(&reply.id);
    let field = reply_field(&reply.id);
    let draft = reply_draft_key(&reply.id);
    let text = ctx.state.field_text(&field);
    let extras = ctx.state.features.composer.extras.get(&draft);
    let uploading = extras.is_some_and(|extras| {
        let mut files = extras.attachments.iter();
        files.any(|file| !matches!(file.state, UploadState::Ready(_)))
    });
    let written =
        !text.trim().is_empty() || extras.is_some_and(|extras| *extras != DraftExtras::default());
    let busy = pending.is_some();
    let opening = ctx.state.is_opening_reply_chat();

    let dispatcher_model = ctx
        .state
        .settings
        .as_ref()
        .map(|s| s.orchestration_dispatch_model.trim())
        .filter(|s| !s.is_empty());
    let model = reply
        .model
        .as_deref()
        .or_else(|| reply.turns.last()?.model.as_deref())
        .or(dispatcher_model)
        .or_else(|| ctx.state.chat.as_ref().map(|chat| chat.model.as_str()))
        .map(|model| format_task_model_label(model, ctx.state.features.settings.models.as_ref()))
        .filter(|model| !model.is_empty());

    let mut details = Vec::new();
    if let Some(model) = model {
        details.push(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 1.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_hover)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(999.0)
                .child(label(model, 11.0, FontWeight::Regular, tokens.text_secondary)),
        );
    }
    let thread_chips = chips(ctx, reply);
    if !thread_chips.is_empty() {
        details.push(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
                .children(thread_chips),
        );
    }

    let mut turns = stick_to_end(
        body(ctx, &format!("reply-body-{}", reply.id)).with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(1.0)
                .min_h(0.0)
                .padding(Edges::new(16.0, 22.0, 18.0, 22.0))
                .gap(16.0)
                .clip(),
        ),
        ctx.ui,
        format!("{}-{busy}", reply.turns.len()),
    );
    for turn in &reply.turns {
        turns = turns.child(answered(ctx, turn));
    }
    if let Some(pending) = pending {
        let mut section = Element::column(Role::Region)
            .with_test_id("reply-pending")
            .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0));
        if !pending.prompt_text.trim().is_empty() {
            section = section.child(asked(ctx, &format!("pending-{}", reply.id), &pending.prompt_text));
        }
        section = match ctx.state.streaming_reply(&reply.id) {
            Some(live) => section.child(markdown(
                ctx,
                &format!("reply-live-{}", reply.id),
                live,
                None,
            )),
            None => section.child(
                Element::row(Role::Status)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                    .child(Element::icon(IconKind::Loader2, tokens.text_muted, 12.0))
                    .child(label(
                        ctx.state.reply_status(&reply.id),
                        12.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            ),
        };
        turns = turns.child(section);
    }

    let send = UiAction::from(CardsAction::SendReply(reply.id.clone()));
    let input = box_composer(
        ctx,
        &Composer {
            field: &field,
            draft: &draft,
            value: text,
            placeholder: "Reply to Roger or turn this into action…",
            lines: 1..=8,
            submit: send.clone(),
            send_label: "Reply",
            stop: None,
            catch_all: true,
        },
    );
    let mut actions = split_wrapping_row(8.0)
        .child(
            label(
                "Select text to Quote · Reply in-card or spin up a thread",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        )
        .child(
            wrapping_row(8.0)
                .child(
                    CardButton::new(
                        "reply-to-chat",
                        "Continue in Chat",
                        UiAction::from(CardsAction::ContinueReplyInChat(reply.id.clone())),
                    )
                    .variant(ButtonVariant::Ghost)
                    .icon(IconKind::MessageSquare)
                    .enabled(!busy && !opening)
                    .build(ctx),
                )
                .child(
                    CardButton::new(
                        "reply-dismiss",
                        "Dismiss",
                        UiAction::DismissDeckCard(card.id.clone()),
                    )
                    .variant(ButtonVariant::Ghost)
                    .icon(IconKind::X)
                    .kbd("⌘2")
                    .enabled(!opening)
                    .build(ctx),
                )
                .child(
                    CardButton::new("reply-send", "Reply", send)
                        .variant(ButtonVariant::Primary)
                        .enabled(written && !busy && !opening && !uploading)
                        .build(ctx),
                ),
        );
    actions.style.flex_shrink = 0.0;

    let mut reply_head = head_with_controls(
        ctx,
        "Roger Reply",
        tokens.warning,
        details,
        copy_button(ctx, reply),
        (active_idx, total),
    );
    if let Some(left) = reply_head.children.first_mut() {
        if let Some(kind_row) = left.children.first_mut() {
            if let Some(dot) = kind_row.children.first_mut() {
                *dot = Element::pixel_art(PixelSpriteKind::RogerAppIcon, 16.0);
            }
        }
    }
    base.with_label("Roger Reply")
        .child(reply_head)
        .child(divider(tokens))
        .child(turns)
        .child(divider(tokens))
        .child(
            Element::column(Role::Region)
                .with_label("Reply to Roger")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(12.0, 22.0, 14.0, 22.0))
                        .gap(10.0)
                        .align(Align::Stretch)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_chat)
                .child(input)
                .child(actions),
        )
}
