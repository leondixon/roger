use super::comments::{framed, quoted};
use super::editing::{action, mode};
use crate::features::composer::{attach_button, surface_id, tray, Composer};
use crate::features::widgets::{small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, DocMode, DocumentAction, IconKind, LayerKind, Point, Role, SubmitKey, UiAction,
    UiCommand,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::ButtonVariant;
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::OrchArtifact;
use roger_state::features::artifacts::documents::{quote_draft_key, quote_input_id};

const SHORTEST: usize = 3;
const LONGEST: usize = 600;
const CARD_WIDTH: f32 = 420.0;

pub fn region(artifact: &OrchArtifact) -> String {
    format!("artifact-passage-{}", artifact.id)
}

pub fn toolbar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    if ctx.state.features.define.active.is_some() {
        return None;
    }
    let selected = ctx.ui.selection()?;
    let documents = &ctx.state.features.artifacts.documents;
    let quoting = documents
        .quote
        .as_ref()
        .is_some_and(|quote| quote.artifact_id == artifact.id);
    if quoting
        || selected.region != region(artifact)
        || !ctx.state.is_markdown_artifact(&artifact.id)
        || mode(ctx, artifact) == DocMode::Source
    {
        return None;
    }
    let text = selected.text.trim();
    if text.chars().count() < SHORTEST {
        return None;
    }
    let text: String = text.chars().take(LONGEST).collect();
    let tokens = ctx.tokens;
    let mut bar = Element::row(Role::Menu)
        .with_test_id("artifact-selection")
        .with_label("Selected passage")
        .with_style(LayoutStyle::row().p(4.0).gap(4.0).align(Align::Center))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .children(crate::features::chats::quote_actions(ctx, &text))
        .children(crate::features::define::define_button(ctx, selected));
    if ctx.state.is_document_artifact(artifact) {
        bar = bar.child(small_button(
            ctx,
            "artifact-annotate",
            "+ Add note",
            ButtonVariant::Secondary,
            Some(IconKind::Edit),
            action(DocumentAction::DiscussPassage {
                artifact_id: artifact.id.clone(),
                text,
                heading: None,
            }),
        ));
    } else {
        bar = bar
            .child(small_button(
                ctx,
                "artifact-quote",
                "Quote in side chat",
                ButtonVariant::Ghost,
                Some(IconKind::MessageSquare),
                action(DocumentAction::DiscussPassage {
                    artifact_id: artifact.id.clone(),
                    text: text.clone(),
                    heading: None,
                }),
            ))
            .child(small_button(
                ctx,
                "artifact-annotate",
                "Annotate selection",
                ButtonVariant::Secondary,
                Some(IconKind::Edit),
                action(DocumentAction::QuoteSelection {
                    artifact_id: artifact.id.clone(),
                    quote: text,
                    heading: None,
                }),
            ));
    }
    let bounds = selected.bounds;
    Some(bar.with_layer(LayerSpec {
        kind: LayerKind::Popover,
        anchor: Some(Anchor::Point(Point::new(bounds.x, bounds.y))),
        placement: Placement {
            side: Side::Top,
            align: Align::Start,
            offset: 4.0,
        },
        dismiss: Some(UiAction::Ui(UiCommand::ClearSelection)),
        takes_focus: false,
        autofocus: None,
        inert: false,
    }))
}

pub fn quote_card(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let tokens = ctx.tokens;
    let id = &artifact.id;
    let documents = &ctx.state.features.artifacts.documents;
    let quote = documents.quote.as_ref().filter(|q| q.artifact_id == *id)?;
    let field = quote_input_id(id);
    let draft = quote_draft_key(id);
    let value = ctx.state.field_text(&field);
    let placeholder = "Write your comment on this passage…";
    let add = action(DocumentAction::AddQuoteComment(id.clone()));
    let props = Composer {
        field: &field,
        draft: &draft,
        value,
        placeholder,
        lines: 2..=6,
        submit: add.clone(),
        send_label: "Add comment",
        stop: None,
        catch_all: false,
    };
    let mut editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(value),
            placeholder,
            size: tokens.size_sm,
            lines: 2..=6,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(add.clone()),
            spellcheck: true,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label(placeholder);
    editor.interact_mut().escape = Some(action(DocumentAction::CancelQuote));
    let empty = value.trim().is_empty() && !ctx.state.features.composer.extras.contains_key(&draft);
    let adding = ctx.state.is_adding_comment(id);
    let buttons = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(attach_button(ctx, &props))
        .child(roger_kit::spacer())
        .child(small_button(
            ctx,
            "quote-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            action(DocumentAction::CancelQuote),
        ))
        .child(
            small_button(
                ctx,
                "quote-add",
                "Add comment",
                if empty || adding {
                    ButtonVariant::Ghost
                } else {
                    ButtonVariant::Primary
                },
                None,
                add,
            )
            .with_disabled(empty || adding),
        );
    let card = Element::column(Role::Dialog)
        .with_test_id(surface_id(&props))
        .with_label("Annotate selected text")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .max_w(CARD_WIDTH)
                .shrink(0.0)
                .p(12.0)
                .gap(8.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.accent_border))
        .with_radius(tokens.radius_lg)
        .accepts_files()
        .child(text_line(
            "Annotate selected text",
            tokens.size_xs,
            tokens.text_muted,
        ))
        .child(quoted(
            ctx,
            &quote.artifact_id,
            &quote.quote,
            quote.heading.as_deref(),
        ))
        .children(tray(ctx, &draft))
        .child(framed(ctx, editor, &field))
        .child(buttons);
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .p(12.0)
                    .align(Align::Center),
            )
            .child(card),
    )
}
