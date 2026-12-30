use super::shell::{prose, CardButton};
use crate::main_view::RenderCtx;
use roger_core::{Border, Edges, FontWeight, IconKind, NativeAction, Role, UiAction};
use roger_kit::{mono_line, wrapping_row, ButtonVariant};
use roger_layout::{Element, LayoutStyle};
use roger_state::features::cards::tool_fix::{ToolOffer, ToolStage};

pub(crate) fn tool_buttons(
    ctx: &RenderCtx<'_>,
    prefix: &str,
    offer: &ToolOffer,
    kbd: Option<&str>,
) -> Vec<Element> {
    let install_id = format!("{prefix}-install");
    let install = |text: String, icon| {
        let button = CardButton::new(&install_id, text, offer.install())
            .variant(ButtonVariant::Primary)
            .icon(icon);
        match kbd {
            Some(kbd) => button.kbd(kbd),
            None => button,
        }
    };
    let terminal_id = format!("{prefix}-show-terminal");
    let terminal = |variant| {
        offer.terminal().map(|action| {
            CardButton::new(&terminal_id, "Show terminal", action)
                .variant(variant)
                .icon(IconKind::Terminal)
        })
    };
    match &offer.stage {
        ToolStage::Offer => vec![install(offer.label(), IconKind::Download).build(ctx)],
        ToolStage::Starting => vec![install("Starting…".to_string(), IconKind::Download)
            .enabled(false)
            .build(ctx)],
        ToolStage::Running { .. } => terminal(ButtonVariant::Primary)
            .map(|button| match kbd {
                Some(kbd) => button.kbd(kbd),
                None => button,
            })
            .map(|button| button.build(ctx))
            .into_iter()
            .collect(),
        ToolStage::Failed { .. } => {
            let retry = install("Try again".to_string(), IconKind::RotateCw).build(ctx);
            let shown = terminal(ButtonVariant::Secondary).map(|button| button.build(ctx));
            std::iter::once(retry).chain(shown).collect()
        }
        ToolStage::Done | ToolStage::Refused { .. } => Vec::new(),
    }
}

pub(crate) fn tool_note(ctx: &RenderCtx<'_>, prefix: &str, offer: &ToolOffer) -> Option<Element> {
    let tokens = ctx.tokens;
    let note = offer.note()?;
    let line = prose(&note, 12.0, FontWeight::Medium, tokens.text_primary)
        .with_test_id(format!("{prefix}-install-note"))
        .with_label(note);
    let mut column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
        .child(line);
    if let ToolStage::Refused {
        command: Some(command),
        ..
    } = &offer.stage
    {
        let copy_id = format!("{prefix}-copy-command");
        let mut row = wrapping_row(8.0)
            .child(
                Element::row(Role::CodeBlock)
                    .with_test_id(format!("{prefix}-install-command"))
                    .with_label(command.clone())
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(8.0, 4.0))
                            .min_w(0.0)
                            .max_w_full(),
                    )
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(tokens.radius_sm)
                    .child(mono_line(command, 11.5, tokens.text_primary)),
            )
            .child(
                CardButton::new(
                    &copy_id,
                    "Copy",
                    UiAction::Native(NativeAction::CopyText(command.clone())),
                )
                .icon(IconKind::Copy)
                .build(ctx),
            );
        row.style = row.style.w_full().shrink(0.0);
        column = column.child(row);
    }
    Some(column)
}
