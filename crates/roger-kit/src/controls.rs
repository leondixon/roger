use crate::primitives::{badge, hstack, label, paragraph, Tone};
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, Rect, ResolvedTokens, Role,
    TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub fn focus_ringed(element: Element, focused: bool, tokens: &ResolvedTokens) -> Element {
    let border = element
        .border
        .unwrap_or(Border::new(1.0, Color::TRANSPARENT));
    let color = if focused {
        tokens.focus_ring
    } else {
        border.color
    };
    element.with_border(Border::new(border.width, color))
}

#[allow(clippy::too_many_arguments)]
pub fn button(
    test_id: &str,
    text: impl Into<String>,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = text.into();
    let (bg, base_border, fg) = match variant {
        ButtonVariant::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        ),
        ButtonVariant::Secondary => (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        ButtonVariant::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            Color::TRANSPARENT,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
        ButtonVariant::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::TRANSPARENT,
            Color::WHITE,
        ),
    };

    let border = Border::new(1.0, if focused { tokens.focus_ring } else { base_border });

    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(12.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(border)
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);

    if let Some(icon_kind) = icon {
        el = el.child(Element::icon(icon_kind, fg, 14.0));
    }
    if !text.is_empty() {
        el = el.child(label(text, 12.5, FontWeight::Medium, fg));
    }
    el
}

pub fn chip_toggle(
    test_id: &str,
    text: impl Into<String>,
    active: bool,
    icon: Option<IconKind>,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = text.into();
    let (bg, border_color, fg) = if active {
        (
            if hovered {
                tokens.accent_color.with_alpha(0.24)
            } else {
                tokens.accent_soft
            },
            tokens.accent_border,
            tokens.accent_text,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            tokens.border_subtle,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        )
    };

    let mut el = Element::row(Role::Switch)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_action(action)
        .with_focusable(true)
        .with_selected(active)
        .with_checked(Some(active))
        .with_cursor(CursorKind::Pointer);

    if let Some(icon_kind) = icon {
        el = el.child(Element::icon(icon_kind, fg, 11.0));
    }
    if !text.is_empty() {
        el = el.child(label(text, tokens.size_xs, FontWeight::Medium, fg));
    }
    el
}

pub fn tab_pill(
    test_id: &str,
    text: impl Into<String>,
    badge_text: Option<&str>,
    selected: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = text.into();
    let (bg, border_color, fg, weight) = if selected {
        (
            tokens.bg_selected,
            tokens.border_medium,
            tokens.text_strong,
            FontWeight::SemiBold,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.border_subtle
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            FontWeight::Medium,
        )
    };

    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(label(text, tokens.size_sm, weight, fg));

    if let Some(count_text) = badge_text {
        let tone = if selected { Tone::Accent } else { Tone::Muted };
        let (pill_bg, pill_border, pill_fg) = tone.colors(tokens);
        el = el.child(
            Element::row(Role::Badge)
                .with_label(count_text)
                .with_style(
                    LayoutStyle::row()
                        .px(6.0)
                        .py(1.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(pill_bg)
                .with_border(Border::new(1.0, pill_border))
                .with_radius(999.0)
                .child(label(count_text, tokens.size_2xs, FontWeight::SemiBold, pill_fg)),
        );
    }

    el
}

#[allow(clippy::too_many_arguments)]
pub fn option_row(
    test_id: &str,
    title: &str,
    description: Option<&str>,
    recommended: bool,
    selected: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let bg = if selected {
        tokens.accent_soft
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };

    let border_color = if selected {
        tokens.accent_border
    } else if hovered {
        tokens.border_strong
    } else {
        tokens.border_medium
    };

    let mut radio = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(16.0)
                .h(16.0)
                .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.5,
            if selected {
                tokens.accent_color
            } else {
                tokens.border_strong
            },
        ))
        .with_radius(8.0);

    if selected {
        radio = radio.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                .with_background(tokens.accent_color)
                .with_radius(4.0),
        );
    }

    let mut header = hstack(8.0).child(label(
        title,
        tokens.size_base,
        FontWeight::SemiBold,
        tokens.text_strong,
    ));
    if recommended {
        header = header.child(badge("Recommended", Tone::Accent, tokens));
    }

    let mut body = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).gap(4.0))
        .child(header);

    if let Some(desc) = description {
        if !desc.is_empty() {
            body = body.child(paragraph(
                desc,
                tokens.size_sm,
                tokens.text_secondary,
                tokens.line_height,
            ));
        }
    }

    Element::row(Role::ListItem)
        .with_test_id(test_id)
        .with_label(title)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .w_full()
                .p(12.0)
                .gap(10.0)
                .align(Align::Start),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_checked(Some(selected))
        .with_cursor(CursorKind::Pointer)
        .child(radio)
        .child(body)
}

pub fn switch_sm(checked: bool, tokens: &ResolvedTokens) -> Element {
    let track_bg = if checked {
        tokens.accent_color
    } else {
        tokens.bg_surface_active
    };
    let thumb_bg = if checked {
        tokens.text_on_accent
    } else {
        tokens.text_secondary
    };
    let thumb_left = if checked { 13.0 } else { 3.0 };

    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(26.0).h(16.0).shrink(0.0))
        .with_background(track_bg)
        .with_radius(8.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().absolute(Rect::new(thumb_left, 3.0, 10.0, 10.0)))
                .with_background(thumb_bg)
                .with_radius(5.0),
        )
}

pub fn autonomy_toggle(
    test_id: &str,
    active: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    mode_toggle(test_id, "Auto", active, action, hovered, tokens)
}

pub fn mode_toggle(
    test_id: &str,
    name: &str,
    active: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let (bg, border_color, fg) = if active {
        (
            if hovered {
                tokens.accent_color.with_alpha(0.24)
            } else {
                tokens.accent_soft
            },
            tokens.accent_border,
            tokens.accent_text,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        )
    };

    let tooltip = if active {
        "Autonomous mode on — click to turn off"
    } else {
        "Turn on autonomous mode for this thread"
    };
    let mut el = Element::row(Role::Switch)
        .with_test_id(test_id)
        .with_label(name)
        .with_body_tracking()
        .with_tooltip(tooltip)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::new(2.0, 6.0, 2.0, 7.0))
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_action(action)
        .with_focusable(true)
        .with_selected(active)
        .with_checked(Some(active))
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Bolt, fg, 11.0))
        .child(Element::text(
            name,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 1.0,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(switch_sm(active, tokens));

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    el
}

#[allow(clippy::too_many_arguments)]
pub fn button_with_kbd(
    test_id: &str,
    label_text: impl Into<String>,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    trailing_icon: Option<IconKind>,
    kbd: Option<&str>,
    action: UiAction,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = label_text.into();
    let (bg, base_border, fg) = match variant {
        ButtonVariant::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        ),
        ButtonVariant::Secondary => (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        ButtonVariant::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            Color::TRANSPARENT,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
        ButtonVariant::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::TRANSPARENT,
            Color::WHITE,
        ),
    };

    let border = Border::new(1.0, if focused { tokens.focus_ring } else { base_border });

    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .padding(Edges::xy(10.0, 0.0))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(border)
        .with_radius(7.0)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    let icon_size = if variant == ButtonVariant::Primary {
        13.0
    } else {
        12.0
    };
    if let Some(icon_kind) = icon {
        el = el.child(Element::icon(icon_kind, fg, icon_size));
    }
    if !text.is_empty() {
        el = el.child(label(text, 12.0, FontWeight::Medium, fg));
    }
    if let Some(trailing) = trailing_icon {
        el = el.child(Element::icon(trailing, fg, icon_size));
    }
    if let Some(k) = kbd {
        let kbd_bg = if variant == ButtonVariant::Primary {
            tokens.text_on_accent.with_alpha(0.18)
        } else {
            tokens.bg_selected
        };
        el = el.child(
            Element::row(Role::Region)
                .with_label(k)
                .with_style(
                    LayoutStyle::row()
                        .h(18.0)
                        .padding(Edges::xy(5.0, 1.0))
                        .margin(Edges::new(0.0, 0.0, 0.0, 5.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(kbd_bg)
                .with_radius(4.0)
                .child(Element::text(
                    k,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.0,
                        weight: FontWeight::Medium,
                        line_height: 1.6,
                        color: fg.with_alpha(0.85),
                        align: TextAlign::Center,
                        wrap: false,
                    },
                )),
        );
    }
    el
}

#[allow(clippy::too_many_arguments)]
pub fn send_button(
    test_id: &str,
    enabled: bool,
    amber: bool,
    size: f32,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fill = if !enabled {
        tokens.bg_surface_active.with_alpha(0.7)
    } else if amber {
        if hovered {
            match tokens.theme {
                ThemeMode::Dark => Color::from_rgba8(0xe3, 0xa8, 0x61, 0xff),
                ThemeMode::Light => Color::from_rgba8(0x88, 0x55, 0x16, 0xff),
            }
        } else {
            tokens.spark
        }
    } else if hovered {
        tokens.accent_hover
    } else {
        tokens.accent_color
    };

    let icon_color = if !enabled {
        tokens.text_secondary.with_alpha(0.7)
    } else if amber && tokens.theme == ThemeMode::Dark {
        Color::from_rgba8(0x14, 0x12, 0x10, 0xff)
    } else {
        tokens.text_on_accent
    };

    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label("Send")
        .with_style(
            LayoutStyle::row()
                .w(size)
                .h(size)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(fill)
        .with_radius(size * 0.5)
        .with_action(action)
        .with_disabled(!enabled)
        .with_focusable(enabled)
        .with_cursor(if enabled {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        })
        .child(Element::icon(IconKind::ArrowUp, icon_color, (size * 0.533).round()))
}

#[allow(clippy::too_many_arguments)]
pub fn flat_radio_option(
    test_id: &str,
    label_text: &str,
    description: Option<&str>,
    recommended: bool,
    selected: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let bg = if selected {
        tokens.accent_color.with_alpha(0.08)
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };

    let mut radio = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(15.0)
                .h(15.0)
                .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.5,
            if selected {
                tokens.accent_text
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(7.5);

    if selected {
        radio = radio.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                .with_background(tokens.accent_text)
                .with_radius(3.5),
        );
    }

    let label_weight = if selected {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };

    let mut top = hstack(8.0).child(label(label_text, 13.0, label_weight, tokens.text_strong));
    if recommended {
        top = top.child(
            label("Recommended", 10.0, FontWeight::SemiBold, tokens.accent_text)
                .with_letter_spacing_em(0.02),
        );
    }

    let mut body = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).gap(2.0))
        .child(top);

    if let Some(desc) = description {
        if !desc.is_empty() {
            body = body.child(paragraph(
                desc,
                11.0,
                tokens.text_secondary,
                tokens.line_height,
            ));
        }
    }

    let mut el = Element::row(Role::ListItem)
        .with_test_id(test_id)
        .with_label(label_text)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 12.0))
                .gap(11.0)
                .align(Align::Start),
        )
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_checked(Some(selected))
        .with_cursor(CursorKind::Pointer)
        .child(radio)
        .child(body);

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    el
}

#[allow(clippy::too_many_arguments)]
pub fn deck_tab_pill(
    test_id: &str,
    label_text: impl Into<String>,
    dot_color: Color,
    selected: bool,
    action: UiAction,
    hovered: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let text = label_text.into();
    let (bg, border, fg) = if selected {
        (
            tokens.bg_surface,
            Some(Border::new(1.0, tokens.border_subtle)),
            tokens.text_strong,
        )
    } else if hovered {
        (tokens.bg_surface_hover, None, tokens.text_primary)
    } else {
        (Color::TRANSPARENT, None, tokens.text_muted)
    };

    let dot = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
        .with_background(dot_color)
        .with_radius(3.0);

    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .padding(Edges::xy(8.0, 0.0))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(dot)
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    if let Some(b) = border {
        el = el.with_border(b);
    }
    el
}

#[cfg(test)]
mod focus_size_tests {
    use super::*;
    use roger_core::{ApproxTextMeasurer, PaintCommand, Rect, Size, TextMeasurer, ThemeMode};
    use roger_layout::compute_frame;

    fn placed(element: Element) -> Vec<Rect> {
        let root = Element::column(Role::Region)
            .with_style(LayoutStyle::column().align(Align::Start).gap(4.0))
            .child(element)
            .child(label("after", 12.0, FontWeight::Regular, Color::WHITE));
        let frame = compute_frame(&root, Size::new(400.0, 200.0), &ApproxTextMeasurer);
        let stops = frame.interaction.stops.iter().map(|stop| stop.bounds);
        let drawn = frame.paint_list.commands.iter().filter_map(|command| match command {
            PaintCommand::Text { bounds, .. } | PaintCommand::Icon { bounds, .. } => Some(*bounds),
            _ => None,
        });
        stops.chain(drawn).collect()
    }

    #[test]
    fn focus_never_moves_or_resizes_a_button_or_what_is_around_it() {
        let tokens = crate::tests::sample_tokens(ThemeMode::Dark);
        let icon = Some(IconKind::Flag);
        let act = || UiAction::FocusComposer;
        for variant in [
            ButtonVariant::Primary,
            ButtonVariant::Secondary,
            ButtonVariant::Ghost,
            ButtonVariant::Danger,
        ] {
            for hovered in [false, true] {
                let plain =
                    |focused| button("b", "Save", variant, icon, act(), hovered, focused, &tokens);
                let keyed = |focused| {
                    button_with_kbd(
                        "b",
                        "Save",
                        variant,
                        icon,
                        None,
                        Some("⌘S"),
                        act(),
                        hovered,
                        focused,
                        &tokens,
                    )
                };
                assert_eq!(placed(plain(true)), placed(plain(false)), "{variant:?}");
                assert_eq!(placed(keyed(true)), placed(keyed(false)), "{variant:?}");
            }
            let bare = || button("b", "Save", variant, None, act(), false, false, &tokens);
            assert_eq!(
                placed(focus_ringed(bare(), true, &tokens)),
                placed(bare()),
                "{variant:?}"
            );
        }
    }

    #[test]
    fn mode_toggle_matches_css_dimensions() {
        let tokens = crate::tests::sample_tokens(ThemeMode::Dark);
        let toggle = autonomy_toggle("auto", false, UiAction::ToggleAutonomous, false, &tokens);
        let root = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Start))
            .child(toggle);
        let frame = compute_frame(&root, Size::new(400.0, 100.0), &ApproxTextMeasurer);
        let bounds = frame
            .interaction
            .stop("auto")
            .expect("mode toggle focus stop")
            .bounds;
        assert_eq!(bounds.height, 22.0);
        let text_w = ApproxTextMeasurer
            .measure(
                "Auto",
                &TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.0,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
                None,
            )
            .width;
        let expected_w = 1.0 + 7.0 + 11.0 + 5.0 + text_w + 5.0 + 26.0 + 6.0 + 1.0;
        assert!(
            (bounds.width - expected_w).abs() < 0.5,
            "got {}, expected {expected_w}",
            bounds.width
        );
    }
}
