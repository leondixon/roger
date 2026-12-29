use super::widgets::{column, row, BtnSize, View};
use roger_core::{IconKind, NativeAction, UiAction};
use roger_kit::{divider, paragraph, ButtonVariant};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{HubCommand, PhoneApp};
use roger_state::features::settings::hub::ACTION_PAIR_PHONE;

const PAIR: &str = "hub-pair-phone";

pub(super) fn section(view: &View<'_>) -> Vec<Element> {
    // why: a paired phone may not pair others.
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let state = view.state;
    let waiting = state.is_loading(HubCommand::OpenPhoneApp {});
    let button = if waiting || !state.can_pair_phone() {
        let text = if waiting { "Setting up…" } else { "Pair a phone" };
        view.disabled_button_sized(PAIR, text, ButtonVariant::Secondary, BtnSize::Sm, true)
    } else {
        view.card_button(
            PAIR,
            "Pair a phone",
            ButtonVariant::Secondary,
            Some(IconKind::Smartphone),
            UiAction::Custom(ACTION_PAIR_PHONE.to_string()),
        )
    };
    let setting = view.setting_custom(
        "Phone app",
        "Serves Roger's mobile site from the hub to devices on your tailnet, and gives you a code to pair a phone. Needs a hub.",
        button,
        true,
    );
    let mut blocks = vec![divider(view.tokens), setting];
    if let Some(app) = &state.features.settings.phone_app {
        blocks.push(pairing(view, app));
    }
    blocks
}

fn pairing(view: &View<'_>, app: &PhoneApp) -> Element {
    let tokens = view.tokens;
    let seconds_left = app.expires_at - view.state.now_ms / 1_000;
    let hint = if seconds_left <= 0 {
        "This code has expired. Press Pair a phone for a new one.".to_string()
    } else {
        format!(
            "Open the link on your phone with Tailscale on, then type the code. It works once, for {} more min.",
            (seconds_left + 59) / 60
        )
    };
    let copy = view.card_button(
        "hub-phone-copy-link",
        "Copy link",
        ButtonVariant::Secondary,
        None,
        UiAction::Native(NativeAction::CopyText(app.url.clone())),
    );
    let mut block = column(8.0)
        .with_test_id("hub-phone-app")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(row(8.0).child(view.mono(&app.url)).child(copy));
    if seconds_left > 0 {
        block = block.child(
            row(0.0)
                .with_test_id("hub-phone-code")
                .with_label(format!("Pairing code {}", app.code))
                .child(view.mono(&app.code)),
        );
    }
    block.child(
        paragraph(&hint, 12.0, tokens.text_secondary, 1.45)
            .with_test_id("hub-phone-hint")
            .with_label(hint.clone()),
    )
}
