use crate::main_view::RenderCtx;
use roger_core::{Border, Color, CursorKind, Edges, FontWeight, IconKind, Role, Shadow, ShellAction};
use roger_kit::{label, paragraph, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use std::path::Path;

pub(super) fn trust_banner(ctx: &RenderCtx<'_>, width: f32) -> Option<Element> {
    let tokens = ctx.tokens;
    let folder = ctx.state.trust_question()?;
    let prompt = &ctx.state.features.shell.trust;
    let name = Path::new(&folder.root)
        .file_name()
        .map_or(folder.root.clone(), |name| {
            name.to_string_lossy().into_owned()
        });
    let title = format!("Trust {name}?");
    let count = folder.servers.len();
    let noun = if count == 1 { "server" } else { "servers" };
    let body = format!(
        "This workspace declares {count} MCP {noun} that agents will run on your machine: {}.",
        folder.servers.join(", ")
    );
    let answer = |id: &str, text: &str, variant, trusted: bool| {
        let saving = prompt.saving == Some(trusted);
        let hovered = ctx.is_hovered(id);
        let (bg, fg) = match variant {
            ButtonVariant::Primary => (
                if hovered {
                    tokens.accent_hover
                } else {
                    tokens.accent_color
                },
                tokens.text_on_accent,
            ),
            _ => (
                if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                },
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                },
            ),
        };
        let mut btn = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text)
            .with_action(
                ShellAction::DecideTrust {
                    root: folder.root.clone(),
                    trusted,
                }
                .into(),
            )
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_background(bg)
            .with_radius(7.0)
            .with_style(
                LayoutStyle::row()
                    .h(26.0)
                    .px(10.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            );
        if saving {
            btn = btn.child(Element::icon(IconKind::Refresh, fg, 12.0));
        }
        btn = btn.child(label(text, 12.0, FontWeight::Medium, fg));
        if prompt.saving.is_some() {
            btn.with_disabled(true).with_effects(0.6, 0.0, 0.0)
        } else {
            btn
        }
    };
    let mut text_col = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w(0.0).grow(1.0).min_w(0.0).gap(2.0))
        .child(
            label(
                title.clone(),
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
        .child(
            Element::column(Role::Text)
                .with_test_id("workspace-trust-body")
                .with_label(body.clone())
                .with_style(LayoutStyle::column().w_full())
                .child(paragraph(body, 12.0, tokens.text_primary, 1.45)),
        );
    if let Some(error) = &prompt.error {
        text_col = text_col.child(
            Element::column(Role::Alert)
                .with_test_id("workspace-trust-error")
                .with_label(error.clone())
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(2.0, 0.0, 0.0, 0.0)),
                )
                .child(paragraph(
                    error.clone(),
                    tokens.size_sm,
                    tokens.danger,
                    tokens.line_height,
                )),
        );
    }
    let lead = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Start),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::ShieldQuestion, tokens.warning, 14.0)),
        )
        .child(text_col);
    let actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::End)
                .shrink(0.0),
        )
        .child(answer(
            "workspace-trust-deny",
            "Don't trust",
            ButtonVariant::Ghost,
            false,
        ))
        .child(answer(
            "workspace-trust-allow",
            "Trust",
            ButtonVariant::Primary,
            true,
        ));
    Some(
        Element::column(Role::Region)
            .with_test_id("workspace-trust")
            .with_label(title)
            .with_style(
                LayoutStyle::column()
                    .w(width)
                    .padding(Edges::all(10.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.warning.with_alpha(0.55)))
            .with_radius(tokens.radius_md)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 12.0,
                blur: 32.0,
                spread: 0.0,
                color: tokens.shadow_toast,
            })
            .child(lead)
            .child(actions),
    )
}
