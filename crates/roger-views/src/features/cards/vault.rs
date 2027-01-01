use super::head::{badge_item, source_badge};
use super::card_header::{card_header, CardHeader};
use super::shell::{body, footer, prose, row, CardButton};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, IconKind, Role, Secrecy,
    SettingsSection, TextAlign, TextStyle, UiAction, VaultCardAction,
};
use roger_kit::{
    badge, divider, label, text_field, wrapping_row, ButtonVariant, FieldProps, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{VaultCard, VaultCardKind};
use roger_state::features::cards::vault::{vault_card_project_field, vault_card_value_field};
use roger_state::DeckCard;

struct Card<'a, 'b> {
    ctx: &'a RenderCtx<'b>,
    card: &'a VaultCard,
    busy: bool,
}

pub fn build_vault_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let vault_card = deck
        .id
        .strip_prefix("vault_card:")
        .and_then(|id| ctx.state.vault_card(id));
    let Some(vault_card) = vault_card else {
        return base;
    };
    let busy = ctx.state.vault_card_busy(&vault_card.id);
    let view = Card {
        ctx,
        card: vault_card,
        busy,
    };

    let head_kind = match vault_card.kind {
        VaultCardKind::RequestSecret => "Request secret",
        VaultCardKind::AddToVault => "Add to vault",
        VaultCardKind::AllowStored => "Allow stored key",
    };

    let mut content = body(ctx, &format!("vault-card-body-{}", vault_card.id));

    if let Some(error) = ctx.state.vault_card_error(vault_card) {
        content = content.child(banner(
            ctx,
            &format!("vault-card:{}:error", vault_card.id),
            Tone::Danger,
            "",
            &error,
            Vec::new(),
        ));
    }

    if !vault_card.reason.trim().is_empty() {
        content = content.child(prose(
            vault_card.reason.trim(),
            13.0,
            FontWeight::Regular,
            tokens.text_primary,
        ));
    }

    match vault_card.kind {
        VaultCardKind::RequestSecret => {
            content = content
                .child(view.secret_value_block())
                .child(view.project_id_block())
                .child(view.grant_checkbox());
        }
        VaultCardKind::AddToVault => {
            content = content
                .child(view.add_to_vault_metadata())
                .child(view.project_id_block())
                .child(view.grant_checkbox());
        }
        VaultCardKind::AllowStored => {
            content = content
                .child(prose(
                    "This key is already in your vault. Allow it and this thread gets it without you pasting it again.",
                    12.5,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ))
                .child(view.grant_checkbox());
        }
    }

    let dismiss_id = format!("vault-card:{}:dismiss", vault_card.id);
    let left = vec![CardButton::new(
        &dismiss_id,
        "Dismiss",
        view.action(VaultCardAction::Dismiss),
    )
    .variant(ButtonVariant::Ghost)
    .enabled(!busy)
    .build(ctx)];

    let right = match vault_card.kind {
        _ if view.needs_bitwarden() => {
            let connect_id = format!("vault-card:{}:connect", vault_card.id);
            vec![CardButton::new(
                &connect_id,
                "Connect Bitwarden",
                UiAction::OpenSettings(SettingsSection::Integrations),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Lock)
            .build(ctx)]
        }
        VaultCardKind::RequestSecret => {
            let submit_id = format!("vault-card:{}:submit", vault_card.id);
            let submit_label = if busy { "Saving…" } else { "Save to Vault" };
            vec![CardButton::new(
                &submit_id,
                submit_label,
                view.action(VaultCardAction::Submit),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Lock)
            .enabled(!busy)
            .build(ctx)]
        }
        VaultCardKind::AddToVault | VaultCardKind::AllowStored => {
            let approve_id = format!("vault-card:{}:approve", vault_card.id);
            let approve_label = match (&vault_card.kind, busy) {
                (VaultCardKind::AllowStored, true) => "Allowing…",
                (VaultCardKind::AllowStored, false) => "Allow",
                (_, true) => "Adding…",
                (_, false) => "Add to Vault",
            };
            vec![CardButton::new(
                &approve_id,
                approve_label,
                view.action(VaultCardAction::Approve),
            )
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Lock)
            .enabled(!busy)
            .build(ctx)]
        }
    };

    base.child({
        let mut header =
            CardHeader::new(ctx, deck, head_kind, tokens.accent_text, (index, total));
        header
            .extras
            .push(badge_item(&vault_card.key, Tone::Accent, tokens));
        header
            .extras
            .extend(source_badge(Some(&vault_card.task_title), tokens));
        card_header(ctx, header)
    })
    .child(divider(tokens))
    .child(content)
    .child(divider(tokens))
    .child(footer(left, right))
}

impl Card<'_, '_> {
    fn needs_bitwarden(&self) -> bool {
        self.card.kind != VaultCardKind::AllowStored
            && !self.ctx.state.features.settings.vault_status.configured
    }

    fn action(&self, action: VaultCardAction) -> UiAction {
        CardsAction::Vault {
            card_id: self.card.id.clone(),
            action,
        }
        .into()
    }

    fn subtitle(&self, text: &str) -> Element {
        label(text, 11.0, FontWeight::SemiBold, self.ctx.tokens.text_muted)
    }

    fn secret_value_block(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let field_id = vault_card_value_field(&self.card.id);
        let reveal_id = format!("vault-card:{}:reveal", self.card.id);
        let revealed = ctx.state.vault_card_revealed(&self.card.id);
        // why: a revealed secret stays out of the accessibility tree via Secrecy::Private.
        let secrecy = if revealed {
            Secrecy::Private
        } else {
            Secrecy::Masked
        };
        let editor = text_field(
            ctx.ui,
            &field_id,
            FieldProps {
                value: Some(ctx.state.vault_card_value(&self.card.id)),
                placeholder: "Paste secret value (stored blindly, never shown to agents)",
                font: FontKind::Mono,
                size: tokens.size_sm,
                on_submit: (!self.busy && !self.needs_bitwarden())
                    .then(|| self.action(VaultCardAction::Submit)),
                secrecy,
                ..Default::default()
            },
            tokens,
        )
        .with_label(format!("Secret value for {}", self.card.key))
        .with_disabled(self.busy);

        let border = if !self.busy && ctx.is_focused(&field_id) {
            tokens.accent_border
        } else {
            tokens.border_medium
        };
        let input_box = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .min_w(0.0)
                    .px(8.0)
                    .py(6.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(editor);

        let reveal_hovered = !self.busy && ctx.is_hovered(&reveal_id);
        let reveal_btn = Element::row(Role::Button)
            .with_test_id(&reveal_id)
            .with_label(if revealed {
                "Hide secret"
            } else {
                "Reveal secret"
            })
            .with_style(
                LayoutStyle::row()
                    .w(30.0)
                    .h(30.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(if reveal_hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_elevated
            })
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(tokens.radius_sm)
            .with_focusable(!self.busy)
            .with_disabled(self.busy)
            .with_cursor(if self.busy {
                CursorKind::Default
            } else {
                CursorKind::Pointer
            })
            .with_action(self.action(VaultCardAction::ToggleReveal))
            .child(Element::icon(
                if revealed {
                    IconKind::EyeOff
                } else {
                    IconKind::Eye
                },
                tokens.text_secondary,
                14.0,
            ));

        let input_row = row().child(input_box).child(reveal_btn);
        let input_row = if self.busy {
            input_row.with_effects(0.65, 0.0, 0.0)
        } else {
            input_row
        };

        let mut header = wrapping_row(8.0)
            .child(self.subtitle("Secret value"))
            .child(badge(&self.card.key, Tone::Neutral, tokens));
        header.style = header.style.w_full().shrink(0.0);
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
            .child(header)
            .child(input_row)
    }

    fn project_id_block(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let field_id = vault_card_project_field(&self.card.id);
        let on_submit = match self.card.kind {
            VaultCardKind::RequestSecret => VaultCardAction::Submit,
            VaultCardKind::AddToVault | VaultCardKind::AllowStored => VaultCardAction::Approve,
        };
        let editor = text_field(
            ctx.ui,
            &field_id,
            FieldProps {
                value: Some(ctx.state.vault_card_project_id(self.card)),
                placeholder: "Default Bitwarden project ID (optional)",
                font: FontKind::Mono,
                size: tokens.size_sm,
                on_submit: (!self.busy && !self.needs_bitwarden()).then(|| self.action(on_submit)),
                secrecy: Secrecy::Open,
                ..Default::default()
            },
            tokens,
        )
        .with_label("Bitwarden project ID")
        .with_disabled(self.busy);

        let border = if !self.busy && ctx.is_focused(&field_id) {
            tokens.accent_border
        } else {
            tokens.border_medium
        };
        let input_box = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(editor);
        let input_box = if self.busy {
            input_box.with_effects(0.65, 0.0, 0.0)
        } else {
            input_box
        };

        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(5.0).shrink(0.0))
            .child(self.subtitle("Target Bitwarden project ID (optional)"))
            .child(input_box)
    }

    fn add_to_vault_metadata(&self) -> Element {
        let tokens = self.ctx.tokens;
        let mut header = wrapping_row(8.0)
            .child(Element::icon(IconKind::Lock, tokens.accent_text, 13.0))
            .child(label(
                "Staged blind drop",
                12.0,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(badge(&self.card.key, Tone::Accent, tokens));
        header.style = header.style.w_full().shrink(0.0);
        let mut box_col = Element::column(Role::Region)
            .with_test_id(format!("vault-card:{}:metadata", self.card.id))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 10.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(header);

        let mut meta_parts = Vec::new();
        if let Some(len) = self.card.byte_len {
            meta_parts.push(format!("{len} bytes"));
        }
        if let Some(prefix) = self
            .card
            .sha256_prefix
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            meta_parts.push(format!("SHA-256: {prefix}…"));
        }
        if !meta_parts.is_empty() {
            box_col = box_col.child(Element::text(
                meta_parts.join(" · "),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            ));
        }

        if let Some(note) = self.card.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            box_col = box_col.child(prose(
                note,
                12.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }

        box_col
    }

    fn grant_checkbox(&self) -> Element {
        let tokens = self.ctx.tokens;
        let checked = self.ctx.state.vault_card_grant_to_project(self.card);
        let id = format!("vault-card:{}:grant", self.card.id);
        let live = !self.busy;
        let active = live && (self.ctx.is_hovered(&id) || self.ctx.is_focused(&id));
        let box_el = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(14.0)
                    .h(14.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0);
        let mark = if checked {
            box_el
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0))
        } else {
            box_el.with_border(Border::new(1.5, tokens.text_muted))
        };
        let bg = if checked {
            tokens.accent_soft
        } else if active {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        };
        let title = "Allow for every thread in this project";
        let option = Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(title)
            .with_checked(Some(checked))
            .with_disabled(!live)
            .with_focusable(live)
            .with_cursor(if live {
                CursorKind::Pointer
            } else {
                CursorKind::Default
            })
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(10.0)
                    .align(Align::Center)
                    .px(12.0)
                    .py(10.0)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_md)
            .with_border(Border::new(
                1.0,
                if checked {
                    tokens.accent_border
                } else {
                    tokens.border_medium
                },
            ))
            .with_background(bg)
            .child(mark)
            .child(label(title, 12.5, FontWeight::Medium, tokens.text_primary).ellipsis());
        if live {
            option.with_action(self.action(VaultCardAction::ToggleGrantToProject))
        } else {
            option.with_effects(0.65, 0.0, 0.0)
        }
    }
}
