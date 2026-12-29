//! why: call [`modal`] every frame, open or not, so the closing animation can play.

use crate::{button, label, split_wrapping_row, wrapping_row, ButtonVariant, Interaction};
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
    let (opacity, target, ms, ease) = if open {
        (shown.clamp(0.0, 1.0), 1.0, 180, Ease::Out)
    } else {
        let p = (1.0 - shown).clamp(0.0, 1.0);
        (1.0 - p * p, 0.0, 100, Ease::Linear)
    };
    let dismiss = dismiss.filter(|_| open);
    let mut card = card();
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
            .with_background(Color::rgba(0.0, 0.0, 0.0, 0.50))
            .with_layer(LayerSpec {
                kind: LayerKind::Modal,
                anchor: None,
                placement: Placement::default(),
                dismiss,
                takes_focus: open,
                autofocus: None,
                inert: !open,
            })
            .with_motion(key, 0.0, target, ms, ease)
            .with_effects(opacity, 0.0, 0.0)
            .child(card),
    )
}

fn discard_id(id: &str) -> String {
    format!("{id}:discard")
}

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
    let danger_border = tokens.danger.with_alpha(match tokens.theme {
        roger_core::ThemeMode::Dark => 0.38,
        roger_core::ThemeMode::Light => 0.30,
    });
    let danger_soft = tokens.danger.with_alpha(match tokens.theme {
        roger_core::ThemeMode::Dark => 0.14,
        roger_core::ThemeMode::Light => 0.09,
    });
    Some(
        Element::column(Role::Alert)
            .with_test_id(bar)
            .with_label("Discard unsaved changes?")
            .with_background(danger_soft)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(
                Element::container(Role::Separator)
                    .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
                    .with_background(danger_border),
            )
            .child(
                split_wrapping_row(8.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .min_w(0.0)
                            .padding(Edges::xy(18.0, 12.0))
                            .gap(8.0)
                            .align(Align::Center)
                            .justify(Justify::SpaceBetween)
                            .wrapping()
                            .shrink(0.0),
                    )
                    .child(
                        label(
                            "Discard unsaved changes?",
                            tokens.size_base,
                            FontWeight::Medium,
                            tokens.text_primary,
                        )
                        .ellipsis(),
                    )
                    .child(
                        wrapping_row(8.0)
                            .child(btn(
                                &keep_id,
                                "Keep editing",
                                ButtonVariant::Secondary,
                                keep,
                            ))
                            .child(btn(&discard_btn, "Discard", ButtonVariant::Danger, discard)),
                    ),
            ),
    )
}
