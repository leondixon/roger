use super::widgets::{column, row, View};
use roger_core::{FontWeight, UiAction};
use roger_kit::{divider, label, paragraph, split_wrapping_row, ButtonVariant};
use roger_layout::{Element, LayoutStyle};
use roger_protocol::HubCommand;
use roger_protocol::{DeviceScope, DeviceView, PairingCodeResponse};
use roger_state::features::settings::hub::{
    format_last_seen, ACTION_PAIR_MAC, ACTION_REVOKE_DEVICE_PREFIX,
};

const PAIR: &str = "hub-pair-mac";

pub(super) fn section(view: &View<'_>) -> Vec<Element> {
    // why: a paired phone may not manage devices.
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let state = view.state;
    if !state.can_pair_phone() && state.devices.is_empty() {
        return Vec::new();
    }
    let waiting = state.is_loading(HubCommand::PairMac {});
    let button = if waiting || !state.can_pair_phone() {
        let text = if waiting {
            "Setting up…"
        } else {
            "Pair a Mac"
        };
        view.disabled_button_sized(
            PAIR,
            text,
            ButtonVariant::Secondary,
            super::widgets::BtnSize::Sm,
            true,
        )
    } else {
        view.card_button(
            PAIR,
            "Pair a Mac",
            ButtonVariant::Secondary,
            None,
            UiAction::Custom(ACTION_PAIR_MAC.to_string()),
        )
    };
    let setting = view.setting_custom(
        "Devices",
        "Phones and Macs that use this hub. Revoke one to sign it out.",
        button,
        true,
    );
    let mut blocks = vec![divider(view.tokens), setting];
    if let Some(pairing) = &state.features.settings.mac_pairing {
        blocks.push(code(view, pairing));
    }
    blocks.push(list(view));
    blocks
}

fn code(view: &View<'_>, pairing: &PairingCodeResponse) -> Element {
    let seconds_left = pairing.expires_at - view.state.now_ms / 1_000;
    let hint = if seconds_left <= 0 {
        "This code has expired. Press Pair a Mac for a new one.".to_string()
    } else {
        format!(
            "On the other Mac, open Settings, Workers, Hub, enter this hub's address, and type this code as the token. It works once, for {} more min.",
            (seconds_left + 59) / 60
        )
    };
    let mut block = column(8.0).with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
    if seconds_left > 0 {
        block = block.child(
            row(0.0)
                .with_test_id("hub-mac-code")
                .with_label(format!("Pairing code {}", pairing.code))
                .child(view.mono(&pairing.code)),
        );
    }
    block.child(
        paragraph(&hint, 12.0, view.tokens.text_secondary, 1.45)
            .with_test_id("hub-mac-hint")
            .with_label(hint.clone()),
    )
}

fn list(view: &View<'_>) -> Element {
    let devices: Vec<&DeviceView> = view
        .state
        .devices
        .iter()
        .filter(|device| device.revoked_at.is_none())
        .collect();
    let mut block = column(8.0)
        .with_test_id("hub-devices")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
    if devices.is_empty() {
        return block.child(paragraph(
            "No phones or Macs have paired yet. Macs using the hub token are not listed.",
            12.0,
            view.tokens.text_secondary,
            1.45,
        ));
    }
    for device in devices {
        block = block.child(device_row(view, device));
    }
    block
}

fn device_row(view: &View<'_>, device: &DeviceView) -> Element {
    let tokens = view.tokens;
    let kind = match device.scope {
        DeviceScope::Member => "Mac",
        _ => "Phone",
    };
    let seen = match device.last_seen_at {
        Some(at) => format!(
            "Last seen {}",
            format_last_seen(view.state.now_ms - at * 1_000)
        ),
        None => "Never seen".to_string(),
    };
    let summary = format!("{} · {kind} · {seen}", device.name);
    let id = &device.id;
    let revoke = view.card_button_xs(
        &format!("hub-device-revoke-{id}"),
        "Revoke",
        ButtonVariant::Secondary,
        None,
        UiAction::Custom(format!("{ACTION_REVOKE_DEVICE_PREFIX}{id}")),
    );
    let info = column(2.0)
        .with_style(
            LayoutStyle::column()
                .gap(2.0)
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0),
        )
        .child(label(&device.name, 12.5, FontWeight::SemiBold, tokens.text_strong).ellipsis())
        .child(
            label(
                format!("{kind} · {seen}"),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    let mut line = split_wrapping_row(8.0).child(info).child(revoke);
    line.style.flex_shrink = 0.0;
    line.with_test_id(format!("hub-device-{id}"))
        .with_label(summary)
}
