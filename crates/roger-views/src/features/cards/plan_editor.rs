use super::plan_replies::markdown;
use crate::features::artifacts::editing;
use crate::features::widgets::{banner, small_button};
use crate::main_view::RenderCtx;
use roger_core::{ArtifactsAction, CardsAction, Edges, FontWeight, IconKind, Role};
use roger_kit::{divider, label, scroll_area, spacer, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::DeckCard;

pub(crate) fn plan_edit_button(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let decision_id = card.decision_id.as_deref()?;
    let artifact = ctx.state.plan_artifact(decision_id, &card.task_id)?;
    let editable = ctx.state.inspector_task_id.is_none()
        && ctx.state.artifact_text(&artifact.id).is_some()
        && !ctx.state.is_artifact_truncated(&artifact.id)
        && ctx.state.side_chat_draft(&artifact.id).is_none();
    editable.then(|| {
        small_button(
            ctx,
            "plan-edit",
            "Edit Plan",
            ButtonVariant::Ghost,
            Some(IconKind::Edit),
            CardsAction::EditPlan(decision_id.to_string()).into(),
        )
        .with_tooltip("Edit plan directly before approving")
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
    let body = if edit.preview {
        let preview = scroll_area(ctx.ui, "plan-edit-preview", ctx.tokens)
            .with_label("Plan preview")
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .w_full()
                    .min_h(0.0)
                    .padding(Edges::all(14.0))
                    .gap(12.0)
                    .clip(),
            )
            .child(markdown(
                ctx,
                format!("plan-edit-preview:{}", artifact.id),
                &card.task_id,
                text,
            ));
        editing::split(ctx, artifact, text, preview)
    } else {
        editing::source(ctx, artifact, text)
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
    let mut column = Element::column(Role::Region)
        .with_test_id("plan-editor")
        .with_label("Plan editor")
        .on_escape(CardsAction::CancelPlanEdit.into())
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .child(bar(ctx, artifact, edit.preview))
        .child(divider(ctx.tokens))
        .children(editing::conflict(ctx, artifact))
        .children(replaced)
        .child(body);
    column.style.height = Dim::Px(ctx.viewport.height);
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
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(22.0, 8.0))
                .gap(6.0)
                .align(Align::Center),
        )
        .child(label(
            title,
            12.0,
            FontWeight::SemiBold,
            ctx.tokens.text_primary,
        ))
        .child(spacer())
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
                None,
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
        .child(
            small_button(
                ctx,
                "plan-edit-save",
                if saving { "Saving…" } else { "Save Plan" },
                ButtonVariant::Primary,
                None,
                ArtifactsAction::Save(artifact.id.clone()).into(),
            )
            .with_disabled(!dirty || saving),
        )
}
