use crate::features::widgets::empty_state;
use crate::main_view::RenderCtx;
use roger_core::{Color, DiagramColors, ThemeMode, WebContent};
use roger_layout::{Dim, Element};
use roger_protocol::OrchArtifact;

fn css(color: Color) -> String {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        byte(color.r),
        byte(color.g),
        byte(color.b),
        byte(color.a)
    )
}

pub fn view(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, source: &str) -> Element {
    let tokens = ctx.tokens;
    let surface = format!("artifact-diagram-{}", artifact.id);
    let web = &ctx.state.native.web;
    if let Some(error) = web.get(&surface).and_then(|page| page.error.as_deref()) {
        return empty_state(
            ctx,
            "artifact-diagram-failed",
            "Couldn't show the diagram",
            error,
            Vec::new(),
        );
    }
    let content = WebContent::Diagram {
        source: source.to_string(),
        title: artifact.title.clone(),
        dark: tokens.theme == ThemeMode::Dark,
        colors: DiagramColors {
            background: css(tokens.bg_chat),
            surface: css(tokens.bg_elevated),
            border: css(tokens.border_medium),
            text: css(tokens.text_primary),
            muted: css(tokens.text_muted),
            accent: css(tokens.accent_text),
            danger: css(tokens.danger),
        },
    };
    let mut page =
        Element::web(surface, content).with_label(format!("Diagram: {}", artifact.title));
    page.style.flex_grow = 1.0;
    page.style.width = Dim::Percent(100.0);
    page.style.min_height = Dim::Px(0.0);
    page
}
