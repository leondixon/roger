//! Modal dialogs: a backdrop over the window, focus kept inside and returned afterwards, closing
//! on Escape or a full click on the backdrop. Call [`modal`] every frame, open or not, so the
//! closing animation can play.
//!
//! ```ignore
//! let close = guard_close(ctx.ui, "edit", state.edit_dirty, UiAction::CloseEdit);
//! root.children(modal(ctx.ui, "edit", state.edit_open, Some(close.clone()), || {
//!     card("edit-card", tokens)
//!         .child(form)
//!         .child(discard_bar(ctx.ui, "edit", UiAction::CloseEdit, tokens).unwrap_or(footer))
//! }))
//! ```
//!
//! Pass `None` as `dismiss` while submitting, so nothing closes the dialog.

use crate::{button, label, spacer, ButtonVariant, Interaction};
use roger_core::{
    AnchorTo, Color, Ease, Edges, FontWeight, LayerKind, ResolvedTokens, Role, UiAction, UiCommand,
};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};

pub fn modal(
    ui: &Interaction,
    id: &str,
    open: bool,
    dismiss: Option<UiAction>,
    card: impl FnOnce() -> Element,
) -> Option<Element> {
    let key = format!("modal:{id}");
    let shown = ui.motion.value(&key, 0.0);
    if !open && shown <= 0.0 {
        return None;
    }
    let dismiss = dismiss.filter(|_| open);
    let mut card = card().with_effects(1.0, 0.0, (1.0 - shown) * 8.0);
    // why: only identified elements take clicks, and one on the card must not reach the backdrop.
    card.test_id.get_or_insert_with(|| format!("{id}-card"));
    let mut backdrop = Element::column(Role::Region);
    backdrop.action = dismiss.clone();
    Some(
        backdrop
            .with_test_id(id)
            .with_style(
                LayoutStyle::column()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .p(24.0),
            )
            .with_background(Color::rgba(0.0, 0.0, 0.0, 0.52))
            .with_layer(LayerSpec {
                kind: LayerKind::Modal,
                anchor: None,
                placement: Placement::default(),
                dismiss,
                takes_focus: open,
                autofocus: None,
                inert: !open,
            })
            .with_motion(
                key,
                0.0,
                if open { 1.0 } else { 0.0 },
                if open { 180 } else { 100 },
                Ease::Out,
            )
            .with_effects(shown, 0.0, 0.0)
            .child(card),
    )
}

fn discard_id(id: &str) -> String {
    format!("{id}:discard")
}

/// The action a dialog should close with: `close`, or asking first when there are changes.
pub fn guard_close(ui: &Interaction, id: &str, dirty: bool, close: UiAction) -> UiAction {
    let bar = discard_id(id);
    if !dirty {
        close
    } else if ui.popovers.is_open(&bar) {
        UiAction::Ui(UiCommand::ClosePopover { id: bar })
    } else {
        UiAction::Ui(UiCommand::OpenPopover {
            id: bar,
            anchor: AnchorTo::Node(id.to_string()),
        })
    }
}

/// "Discard unsaved changes?", shown in place of the footer after [`guard_close`] asked.
pub fn discard_bar(
    ui: &Interaction,
    id: &str,
    discard: UiAction,
    tokens: &ResolvedTokens,
) -> Option<Element> {
    let bar = discard_id(id);
    if !ui.popovers.is_open(&bar) {
        return None;
    }
    let keep_id = format!("{bar}-keep");
    let discard_btn = format!("{bar}-confirm");
    let keep = UiAction::Ui(UiCommand::ClosePopover { id: bar.clone() });
    let btn = |id: &str, text: &str, variant, action| {
        button(
            id,
            text,
            variant,
            None,
            action,
            ui.is_hovered(id),
            false,
            tokens,
        )
    };
    Some(
        Element::row(Role::Alert)
            .with_test_id(bar)
            .with_label("Discard unsaved changes?")
            .with_background(tokens.danger.with_alpha(0.12))
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(18.0, 12.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label(
                "Discard unsaved changes?",
                12.5,
                FontWeight::Medium,
                tokens.text_primary,
            ))
            .child(spacer())
            .child(btn(
                &keep_id,
                "Keep editing",
                ButtonVariant::Secondary,
                keep,
            ))
            .child(btn(&discard_btn, "Discard", ButtonVariant::Danger, discard)),
    )
}
