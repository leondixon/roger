use super::plan_replies::markdown;
use crate::features::artifacts::editing;
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, Border, CardsAction, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    Role, TextAlign, TextStyle,
};
use roger_kit::editor::{text_field, FieldProps};
use roger_kit::{
    divider, label, scroll_area, scroll_scope, split_wrapping_row, wrapping_row, ButtonVariant,
    Tone,
};
use roger_layout::{Align, Dim, Element, ElementKind, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::fields::artifact_field;
use roger_state::DeckCard;

pub(crate) fn plan_edit_button(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let decision_id = card.decision_id.as_deref()?;
    let editing_now = ctx
        .state
        .features
        .cards
        .plan_edit
        .as_ref()
        .is_some_and(|edit| edit.decision_id == decision_id);
    if editing_now {
        return None;
    }
    let artifact = ctx.state.plan_artifact(decision_id, &card.task_id)?;
    let editable = ctx.state.inspector_task_id.is_none()
        && ctx.state.artifact_text(&artifact.id).is_some()
        && !ctx.state.is_artifact_truncated(&artifact.id)
        && ctx.state.side_chat_draft(&artifact.id).is_none();
    editable.then(|| {
        let hovered = ctx.is_hovered("plan-edit");
        let focused = ctx.is_focused("plan-edit");
        let fg = if hovered || focused {
            ctx.tokens.text_strong
        } else {
            ctx.tokens.text_muted
        };
        Element::row(Role::Button)
            .with_test_id("plan-edit")
            .with_label("Edit Plan")
            .with_tooltip("Edit plan directly before approving")
            .with_action(CardsAction::EditPlan(decision_id.to_string()).into())
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(4.0)
                    .px(6.0)
                    .py(3.0)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .with_background(if hovered {
                ctx.tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .child(Element::icon(IconKind::Edit, fg, 11.0))
            .child(label("Edit Plan", 11.0, FontWeight::Medium, fg))
    })
}

pub(crate) fn plan_editor(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    // why: the inspector edits the same draft in a field of the same id.
    if ctx.state.inspector_task_id.is_some() {
        return None;
    }
    let decision_id = card.decision_id.as_deref()?;
    let edit = ctx.state.features.cards.plan_edit.as_ref();
    let edit = edit.filter(|edit| edit.decision_id == decision_id)?;
    let artifacts = &ctx.state.artifacts;
    let artifact = artifacts.iter().find(|a| a.id == edit.artifact_id)?;
    let text = ctx.state.document_text(&artifact.id)?;
    let inline_source = {
        let name = format!("Edit {} source", artifact.title);
        let mut field = text_field(
            ctx.ui,
            &artifact_field(&artifact.id),
            FieldProps {
                value: Some(text),
                size: 12.0,
                lines: 1..=100_000,
                ..FieldProps::default()
            },
            ctx.tokens,
        )
        .with_label(name);
        if let ElementKind::Editor(spec) = &mut field.kind {
            spec.style.font = FontKind::Mono;
            spec.style.line_height = 1.6;
        }
        field.border = None;
        field.background = Some(ctx.tokens.bg_chat);
        field.style.width = Dim::Percent(100.0);
        scroll_scope(
            scroll_area(ctx.ui, "plan-edit-source", ctx.tokens),
            ctx.ui,
            artifact.id.as_str(),
        )
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .min_h(0.0)
                    .padding(Edges::xy(14.0, 12.0))
                    .clip(),
            )
            .with_background(ctx.tokens.bg_chat)
            .child(field)
    };
    let body = if edit.preview {
        let preview = scroll_scope(
            scroll_area(ctx.ui, "plan-edit-preview", ctx.tokens),
            ctx.ui,
            artifact.id.as_str(),
        )
            .with_label("Plan preview")
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .w_full()
                    .min_h(0.0)
                    .padding(Edges::xy(16.0, 12.0))
                    .gap(12.0)
                    .clip(),
            )
            .child(markdown(
                ctx,
                format!("plan-edit-preview:{}", artifact.id),
                &card.task_id,
                text,
            ));
        Element::row(Role::Region)
            .with_test_id("artifact-split")
            .with_style(LayoutStyle::row().w_full().min_h(280.0).shrink(0.0))
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w(0.0).grow(1.0).min_w(0.0))
                    .child(inline_source),
            )
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
                    .with_background(ctx.tokens.border_subtle),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w(0.0).grow(1.0).min_w(0.0))
                    .child(preview),
            )
    } else {
        inline_source
    };
    let latest = ctx.state.plan_artifact(decision_id, &card.task_id);
    let replaced = latest.filter(|latest| latest.id != artifact.id).map(|_| {
        banner(
            ctx,
            "plan-edit-replaced",
            Tone::Warning,
            "A newer plan arrived while you were editing",
            "This text belongs to the earlier one. Cancel to read the new plan.",
            Vec::new(),
        )
    });
    let column = Element::column(Role::Region)
        .with_test_id("plan-editor")
        .with_label("Plan editor")
        .on_escape(CardsAction::CancelPlanEdit.into())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .with_background(ctx.tokens.bg_chat)
        .with_border(Border::new(1.0, ctx.tokens.border_medium))
        .with_radius(8.0)
        .child(bar(ctx, artifact, edit.preview))
        .child(divider(ctx.tokens))
        .children(editing::conflict(ctx, artifact))
        .children(replaced)
        .child(body);
    Some(column)
}

fn bar(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, preview: bool) -> Element {
    let dirty = ctx.state.is_artifact_dirty(&artifact.id);
    let saving = ctx
        .state
        .features
        .artifacts
        .documents
        .is_saving(&artifact.id);
    let title = format!(
        "Editing Plan Spec (v{} → v{})",
        artifact.version,
        artifact.version + 1
    );
    let preview_text = if preview {
        "Hide Preview"
    } else {
        "Live Preview"
    };
    let save_btn = small_button(
        ctx,
        "plan-edit-save",
        if saving { "Saving…" } else { "Save Plan" },
        ButtonVariant::Primary,
        Some(IconKind::Save),
        ArtifactsAction::Save(artifact.id.clone()).into(),
    )
    .with_disabled(!dirty || saving);
    let save_btn = if !dirty || saving {
        save_btn.with_effects(0.48, 0.0, 0.0)
    } else {
        save_btn
    };
    let state_label = if saving {
        format!("{title} · Saving…")
    } else if dirty {
        format!("{title} · Unsaved")
    } else {
        title.clone()
    };
    let mut row = split_wrapping_row(8.0)
        .with_background(ctx.tokens.bg_surface)
        .child(
            Element::text(
                title,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: ctx.tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis()
            .with_test_id("artifact-edit-state")
            .with_label(state_label),
        )
        .child(
            wrapping_row(6.0)
                .child(
                    small_button(
                        ctx,
                        "plan-edit-preview-toggle",
                        preview_text,
                        if preview {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        },
                        Some(IconKind::Columns2),
                        CardsAction::TogglePlanPreview.into(),
                    )
                    .with_selected(preview),
                )
                .child(small_button(
                    ctx,
                    "plan-edit-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    Some(IconKind::X),
                    CardsAction::CancelPlanEdit.into(),
                ))
                .child(save_btn),
        );
    row.style = row.style.padding(Edges::xy(10.0, 7.0)).shrink(0.0);
    row
}
