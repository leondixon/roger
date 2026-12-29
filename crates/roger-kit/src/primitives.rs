use roger_core::{
    Border, Color, Edges, FontKind, FontWeight, ResolvedTokens, Role, TextAlign, TextStyle,
    ThemeMode,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Merged,
    Muted,
}

impl Tone {
    pub fn colors(self, tokens: &ResolvedTokens) -> (Color, Color, Color) {
        let (soft_a, border_a) = match tokens.theme {
            ThemeMode::Dark => (0.15, 0.34),
            ThemeMode::Light => (0.11, 0.30),
        };
        match self {
            Self::Neutral => (tokens.bg_surface, tokens.border_medium, tokens.text_primary),
            Self::Accent => (tokens.accent_soft, tokens.accent_border, tokens.accent_text),
            Self::Success => (
                tokens.success.with_alpha(soft_a),
                tokens.success.with_alpha(border_a),
                tokens.success,
            ),
            Self::Warning => (
                tokens.warning.with_alpha(soft_a),
                tokens.warning.with_alpha(border_a),
                tokens.warning,
            ),
            Self::Danger => (
                tokens.danger.with_alpha(soft_a),
                tokens.danger.with_alpha(border_a),
                tokens.danger,
            ),
            Self::Merged => (
                tokens.merged.with_alpha(soft_a),
                tokens.merged.with_alpha(border_a),
                tokens.merged,
            ),
            Self::Muted => (tokens.bg_selected, tokens.border_subtle, tokens.text_muted),
        }
    }

    pub fn dot_color(self, tokens: &ResolvedTokens) -> Color {
        match self {
            Self::Neutral => tokens.text_secondary,
            Self::Accent => tokens.accent_color,
            Self::Success => tokens.success,
            Self::Warning => tokens.warning,
            Self::Danger => tokens.danger,
            Self::Merged => tokens.merged,
            Self::Muted => tokens.text_muted,
        }
    }
}

pub fn tone_colors(tone: Tone, tokens: &ResolvedTokens) -> (Color, Color, Color) {
    tone.colors(tokens)
}

pub fn vstack(gap: f32) -> Element {
    Element::column(Role::Region).with_style(LayoutStyle::column().gap(gap))
}

pub fn hstack(gap: f32) -> Element {
    Element::row(Role::Region).with_style(LayoutStyle::row().gap(gap).align(Align::Center))
}

pub fn wrapping_row(gap: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(gap)
            .align(Align::Center)
            .wrapping()
            .min_w(0.0)
            .max_w_full(),
    )
}

pub fn split_wrapping_row(gap: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(gap)
            .align(Align::Center)
            .justify(Justify::SpaceBetween)
            .wrapping()
            .min_w(0.0),
    )
}

pub fn spacer() -> Element {
    Element::container(Role::Region).with_style(LayoutStyle::default().grow(1.0).shrink(1.0))
}

pub fn divider(tokens: &ResolvedTokens) -> Element {
    Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w_full().h(1.0).shrink(0.0))
        .with_background(tokens.border_subtle)
}

pub fn label(text: impl Into<String>, size: f32, weight: FontWeight, color: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.35,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    )
}

pub fn paragraph(
    text: impl Into<String>,
    size: f32,
    color: Color,
    line_height: f32,
) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight: FontWeight::Regular,
            line_height,
            color,
            align: TextAlign::Left,
            wrap: true,
        },
    )
}

pub fn mono_line(text: impl Into<String>, size: f32, color: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Mono,
            size,
            weight: FontWeight::Regular,
            line_height: 1.45,
            color,
            align: TextAlign::Left,
            wrap: true,
        },
    )
}

pub fn heading(level: u8, text: impl Into<String>, tokens: &ResolvedTokens) -> Element {
    let (size, weight, color) = match level {
        1 => (18.0, FontWeight::Bold, tokens.text_strong),
        2 => (15.0, FontWeight::SemiBold, tokens.text_strong),
        3 => (13.5, FontWeight::SemiBold, tokens.text_primary),
        _ => (tokens.size_base, FontWeight::SemiBold, tokens.text_primary),
    };
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.3,
            color,
            align: TextAlign::Left,
            wrap: true,
        },
    )
    .with_role(Role::Heading)
}

pub fn status_dot(tone: Tone, size: f32, tokens: &ResolvedTokens) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(tone.dot_color(tokens))
        .with_radius(size * 0.5)
}

pub fn badge(text: impl Into<String>, tone: Tone, tokens: &ResolvedTokens) -> Element {
    let text = text.into();
    let (bg, border, fg) = tone.colors(tokens);
    Element::row(Role::Badge)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .px(8.0)
                .py(2.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
                .min_w(0.0)
                .max_w_full(),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0)
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg).ellipsis())
}

pub fn kbd_chip(text: &str, on_primary: bool, tokens: &ResolvedTokens) -> Element {
    let bg = if on_primary {
        Color::rgba(1.0, 1.0, 1.0, 0.18)
    } else {
        tokens.bg_surface_active
    };
    let fg = if on_primary {
        tokens.text_on_accent.with_alpha(0.9)
    } else {
        tokens.text_secondary
    };
    Element::row(Role::Region)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .min_w(16.0)
                .h(16.0)
                .padding(Edges::xy(4.0, 0.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(4.0)
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: 10.5,
                weight: FontWeight::Medium,
                line_height: 1.33,
                color: fg,
                align: TextAlign::Center,
                wrap: false,
            },
        ))
}

pub fn perf_metric_chip(
    name: &str,
    value_text: &str,
    pct: Option<f32>,
    tokens: &ResolvedTokens,
) -> Element {
    let top_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(3.0)
                .align(Align::Center),
        )
        .child(
            label(name, 9.5, FontWeight::Medium, tokens.text_muted)
                .with_letter_spacing_em(0.02)
                .ellipsis(),
        )
        .child(spacer())
        .child(
            label(value_text, 10.5, FontWeight::SemiBold, tokens.text_strong)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );

    let mut track = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().h(3.0).shrink(0.0).clip())
        .with_background(tokens.bg_surface_active)
        .with_radius(1.5);

    if let Some(ratio) = pct.map(|p| p.clamp(0.0, 1.0)) {
        if ratio > 0.0 {
            track = track.child(
                Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .width(Dim::Percent(ratio * 100.0))
                            .h_full(),
                    )
                    .with_background(tokens.success)
                    .with_radius(1.5),
            );
        }
    }

    Element::column(Role::Region)
        .with_label(format!("{name} {value_text}"))
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::new(5.0, 6.0, 6.0, 6.0))
                .gap(5.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.65))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(top_row)
        .child(track)
}
