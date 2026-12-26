use crate::main_view::RenderCtx;
use roger_core::{Border, FontWeight, IconKind, Role, ShellAction};
use roger_kit::{button, hstack, label, paragraph, spacer, ButtonVariant};
use roger_layout::{Align, Element, LayoutStyle};
use std::path::Path;

pub fn trust_banner(ctx: &RenderCtx<'_>) -> Option<Element> {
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
        let button = button(
            id,
            text,
            variant,
            saving.then_some(IconKind::Refresh),
            ShellAction::DecideTrust {
                root: folder.root.clone(),
                trusted,
            }
            .into(),
            ctx.is_hovered(id),
            ctx.is_focused(id),
            tokens,
        )
        .with_label(text);
        if prompt.saving.is_some() {
            button.with_disabled(true).with_effects(0.6, 0.0, 0.0)
        } else {
            button
        }
    };
    let heading = hstack(8.0)
        .child(Element::icon(IconKind::Lock, tokens.warning, 14.0))
        .child(label(
            title.clone(),
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));
    let actions = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(spacer())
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
    let mut banner = Element::column(Role::Region)
        .with_test_id("workspace-trust")
        .with_label(title)
        .with_style(LayoutStyle::column().w_full().p(10.0).gap(6.0).shrink(0.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.warning))
        .with_radius(tokens.radius_md)
        .child(heading)
        .child(
            Element::row(Role::Text)
                .with_test_id("workspace-trust-body")
                .with_label(body.clone())
                .with_style(LayoutStyle::row().w_full())
                .child(paragraph(
                    body,
                    tokens.size_sm,
                    tokens.text_primary,
                    tokens.line_height,
                )),
        );
    if let Some(error) = &prompt.error {
        banner = banner.child(
            Element::row(Role::Alert)
                .with_test_id("workspace-trust-error")
                .with_label(error.clone())
                .with_style(LayoutStyle::row().w_full())
                .child(paragraph(
                    error.clone(),
                    tokens.size_sm,
                    tokens.danger,
                    tokens.line_height,
                )),
        );
    }
    Some(banner.child(actions))
}
