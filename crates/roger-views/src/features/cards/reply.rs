use super::note::box_composer;
use super::shell::{body, footer, markdown, prose, row, CardButton};
use crate::features::composer::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, CardsAction, Color, CursorKind, DocumentsAction, Edges, FontWeight,
    IconKind, InspectorTab, MdEvent, PixelSpriteKind, Role, UiAction,
};
use roger_kit::{divider, hstack, label, spacer, stick_to_end, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::StatusRefTone;
use roger_state::features::cards::reply::{reply_draft_key, reply_field};
use roger_state::features::composer::{DraftExtras, UploadState};
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::threads::thread_context::{
    extract_thread_preview, ReplyCard, ReplyTurnEntry, ThreadContextOptions,
};
use roger_state::DeckCard;

fn asked(ctx: &RenderCtx<'_>, prompt: &str) -> Element {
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
                .child(prose(
                    prompt,
                    13.0,
                    FontWeight::Regular,
                    tokens.text_primary,
                )),
        )
}

fn answered(ctx: &RenderCtx<'_>, turn: &ReplyTurnEntry) -> Element {
    let mut section = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0));
    if !turn.prompt_text.trim().is_empty() {
        section = section.child(asked(ctx, &turn.prompt_text));
    }
    section = section.child(markdown(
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
                    UiAction::from(ArtifactsAction::Open(artifact.id.clone())),
                )
                .icon(IconKind::FileText)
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
                .with_action(UiAction::OpenInspector {
                    task_id: preview.task_id.clone(),
                    tab: InspectorTab::Activity,
                })
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(8.0, 2.0))
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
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
                        .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                        .with_background(dot_color)
                        .with_radius(2.5),
                )
                .child(label(
                    clip_chip_title(&preview.title),
                    11.0,
                    FontWeight::Regular,
                    if hovered {
                        tokens.text_primary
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

    let model = reply
        .model
        .as_ref()
        .or_else(|| reply.turns.last()?.model.as_ref())
        .or_else(|| ctx.state.chat.as_ref().map(|chat| &chat.model))
        .map(|model| format_task_model_label(model, ctx.state.features.settings.models.as_ref()))
        .filter(|model| !model.is_empty());

    let mut head_left = hstack(7.0)
        .with_style(
            LayoutStyle::row()
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(
            hstack(6.0)
                .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 14.0))
                .child(label(
                    "Roger Reply",
                    11.0,
                    FontWeight::SemiBold,
                    tokens.warning,
                )),
        );
    if let Some(model) = model {
        head_left = head_left.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 2.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_hover)
                .with_radius(4.0)
                .child(label(
                    model,
                    10.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                )),
        );
    }
    for chip in chips(ctx, reply) {
        head_left = head_left.child(chip);
    }
    let mut head_right = hstack(8.0);
    if let Some(copy) = copy_button(ctx, reply) {
        head_right = head_right.child(copy);
    }
    head_right = head_right.child(label(
        format!("{} / {total}", active_idx + 1),
        11.0,
        FontWeight::Regular,
        tokens.text_muted,
    ));
    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 9.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(head_left)
        .child(spacer())
        .child(head_right);

    let mut turns = stick_to_end(
        body(ctx, &format!("reply-body-{}", reply.id)),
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
            section = section.child(asked(ctx, &pending.prompt_text));
        }
        section = match ctx.state.streaming_reply(&reply.id) {
            Some(live) => section.child(markdown(
                ctx,
                &format!("reply-live-{}", reply.id),
                live,
                None,
            )),
            None => section.child(label(
                ctx.state.reply_status(&reply.id),
                12.0,
                FontWeight::Regular,
                tokens.text_muted,
            )),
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
    let actions = footer(
        vec![label(
            "Select text to Quote · Reply in-card or spin up a thread",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        )],
        vec![
            CardButton::new(
                "reply-to-chat",
                "Continue in Chat",
                UiAction::from(CardsAction::ContinueReplyInChat(reply.id.clone())),
            )
            .variant(ButtonVariant::Ghost)
            .icon(IconKind::MessageSquare)
            .enabled(!busy && !opening)
            .build(ctx),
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
            CardButton::new("reply-send", "Reply", send)
                .variant(ButtonVariant::Primary)
                .enabled(written && !busy && !opening && !uploading)
                .build(ctx),
        ],
    );

    base.with_label("Roger Reply")
        .child(header)
        .child(divider(tokens))
        .child(turns)
        .child(divider(tokens))
        .child(
            Element::column(Role::Region)
                .with_label("Reply to Roger")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .px(22.0)
                        .py(10.0)
                        .align(Align::Stretch)
                        .shrink(0.0),
                )
                .child(input),
        )
        .child(actions)
}
