use super::search::Search;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind, Rect,
    ResolvedTokens, RichText, Role, Secrecy, SettingsAction, Shadow, SpanChip, TextAlign, TextSpan,
    TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    divider, label, paragraph, popover, scroll_area, split_wrapping_row, text_field, ButtonVariant,
    FieldProps, Interaction, MenuItem, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_state::features::settings::FormError;
use roger_state::AppState;

pub(crate) struct View<'a> {
    pub ctx: &'a RenderCtx<'a>,
    pub state: &'a AppState,
    pub tokens: &'a ResolvedTokens,
    pub search: Search,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BtnSize {
    Xs,
    Sm,
    Md,
}

pub(crate) struct Segment<V> {
    pub label: String,
    pub aria_label: Option<String>,
    pub value: V,
    pub action: UiAction,
    pub swatch: Option<Color>,
    pub dot: Option<Color>,
}

impl<V> Segment<V> {
    pub fn new(label: impl Into<String>, value: V, action: UiAction) -> Self {
        Self {
            label: label.into(),
            aria_label: None,
            value,
            action,
            swatch: None,
            dot: None,
        }
    }

    pub fn swatch(mut self, color: Color) -> Self {
        self.swatch = Some(color);
        self
    }

    pub fn dot(mut self, color: Color) -> Self {
        self.dot = Some(color);
        self
    }

    pub fn aria_label(mut self, text: impl Into<String>) -> Self {
        self.aria_label = Some(text.into());
        self
    }
}

pub(crate) struct Field<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub placeholder: &'a str,
    pub secrecy: Secrecy,
    pub rows: usize,
    pub submit: Option<UiAction>,
    pub value: Option<String>,
    pub align_right: bool,
    pub mono: bool,
}

impl<'a> Field<'a> {
    pub fn new(id: &'a str, label: &'a str, placeholder: &'a str) -> Self {
        Self {
            id,
            label,
            placeholder,
            secrecy: Secrecy::Open,
            rows: 1,
            submit: None,
            value: None,
            align_right: false,
            mono: false,
        }
    }

    pub fn value(mut self, value: String) -> Self {
        self.value = Some(value);
        self
    }

    pub fn secrecy(mut self, secrecy: Secrecy) -> Self {
        self.secrecy = secrecy;
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    pub fn submit(mut self, action: impl Into<UiAction>) -> Self {
        self.submit = Some(action.into());
        self
    }

    pub fn align_right(mut self) -> Self {
        self.align_right = true;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

pub(crate) fn column(gap: f32) -> Element {
    Element::column(Role::Region).with_style(LayoutStyle::column().gap(gap).shrink(0.0))
}

pub(crate) fn row(gap: f32) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(gap).align(Align::Center).shrink(0.0))
}

pub(crate) fn wrapping_row(gap: f32) -> Element {
    roger_kit::wrapping_row(gap)
}

pub(crate) fn fill(gap: f32) -> Element {
    Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .gap(gap)
            .grow(1.0)
            .shrink(1.0)
            .min_w(0.0),
    )
}

pub(crate) fn mix(a: Color, b: Color, t: f32) -> Color {
    let k = 1.0 - t;
    Color::rgba(
        a.r * k + b.r * t,
        a.g * k + b.g * t,
        a.b * k + b.b * t,
        a.a * k + b.a * t,
    )
}

pub(crate) fn switch_md(
    ui: &Interaction,
    id: &str,
    checked: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let key = format!("switch:{id}");
    let target = if checked { 1.0 } else { 0.0 };
    let t = ui.motion.value(&key, target);
    let track_bg = mix(tokens.bg_surface_active, tokens.accent_color, t);
    let thumb_bg = mix(tokens.text_secondary, tokens.text_on_accent, t);
    let thumb_left = 3.0 + t * 14.0;
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(32.0).h(18.0).shrink(0.0))
        .with_background(track_bg)
        .with_radius(9.0)
        .with_motion(key, target, target, 100, Ease::Out)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().absolute(Rect::new(thumb_left, 3.0, 12.0, 12.0)))
                .with_background(thumb_bg)
                .with_radius(6.0),
        )
}

pub(crate) fn switch_sm_animated(
    ui: &Interaction,
    id: &str,
    checked: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let key = format!("switch:{id}");
    let target = if checked { 1.0 } else { 0.0 };
    let t = ui.motion.value(&key, target);
    let track_bg = mix(tokens.bg_surface_active, tokens.accent_color, t);
    let thumb_bg = mix(tokens.text_secondary, tokens.text_on_accent, t);
    let thumb_left = 3.0 + t * 10.0;
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(26.0).h(16.0).shrink(0.0))
        .with_background(track_bg)
        .with_radius(8.0)
        .with_motion(key, target, target, 100, Ease::Out)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().absolute(Rect::new(thumb_left, 3.0, 10.0, 10.0)))
                .with_background(thumb_bg)
                .with_radius(5.0),
        )
}

pub(crate) fn tone_soft_bg(tone: Tone, tokens: &ResolvedTokens) -> Color {
    let dark = tokens.theme == ThemeMode::Dark;
    match tone {
        Tone::Success => tokens.success.with_alpha(if dark { 0.14 } else { 0.10 }),
        Tone::Warning => tokens.warning.with_alpha(0.14),
        Tone::Danger => tokens.danger.with_alpha(if dark { 0.14 } else { 0.09 }),
        Tone::Accent => tokens.accent_soft,
        Tone::Merged => tokens.merged.with_alpha(if dark { 0.15 } else { 0.12 }),
        Tone::Neutral | Tone::Muted => tokens.bg_selected,
    }
}

pub(crate) fn tone_fg(tone: Tone, tokens: &ResolvedTokens) -> Color {
    match tone {
        Tone::Success => tokens.success,
        Tone::Warning => tokens.warning,
        Tone::Danger => tokens.danger,
        Tone::Accent => tokens.accent_text,
        Tone::Merged => tokens.merged,
        Tone::Neutral => tokens.text_secondary,
        Tone::Muted => tokens.text_muted,
    }
}

impl View<'_> {
    pub fn show(&self, entry: &str) -> bool {
        self.search.shows(entry)
    }

    pub fn text(&self, text: &str, size: f32, weight: FontWeight, color: Color) -> Element {
        self.text_lh(text, size, weight, 1.4, color)
    }

    pub fn text_lh(
        &self,
        text: &str,
        size: f32,
        weight: FontWeight,
        line_height: f32,
        color: Color,
    ) -> Element {
        let style = TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height,
            color,
            align: TextAlign::Left,
            wrap: true,
        };
        let parts = self.search.parts(text);
        if parts.iter().all(|(_, hit)| !hit) {
            return Element::text(text, style);
        }
        let spans = parts
            .into_iter()
            .map(|(part, hit)| {
                let mut span = TextSpan::new(part, &style);
                span.chip = hit.then_some(SpanChip {
                    fill: self.tokens.accent_soft,
                    border: None,
                    radius: 3.0,
                    pad_x: 0.0,
                });
                span
            })
            .collect();
        Element::rich_text(RichText::new(&style, spans))
    }

    pub fn title(&self, text: &str) -> Element {
        self.text_lh(
            text,
            13.0,
            FontWeight::Medium,
            1.45,
            self.tokens.text_strong,
        )
    }

    pub fn detail(&self, text: &str) -> Element {
        self.text_lh(
            text,
            12.0,
            FontWeight::Regular,
            1.4,
            self.tokens.text_secondary,
        )
    }

    pub fn card_detail(&self, text: &str) -> Element {
        self.text_lh(
            text,
            12.0,
            FontWeight::Regular,
            1.45,
            self.tokens.text_secondary,
        )
    }

    pub fn card_detail_code(&self, segments: &[(&str, bool)]) -> Element {
        let base = TextStyle {
            font: FontKind::Sans,
            size: 12.0,
            weight: FontWeight::Regular,
            line_height: 1.45,
            color: self.tokens.text_secondary,
            align: TextAlign::Left,
            wrap: true,
        };
        let code = TextStyle {
            font: FontKind::Mono,
            size: 11.0,
            ..base
        };
        let mut spans = Vec::new();
        for &(text, is_code) in segments {
            let style = if is_code { &code } else { &base };
            for (part, hit) in self.search.parts(text) {
                let mut span = TextSpan::new(part, style);
                span.chip = hit.then_some(SpanChip {
                    fill: self.tokens.accent_soft,
                    border: None,
                    radius: 3.0,
                    pad_x: 0.0,
                });
                spans.push(span);
            }
        }
        Element::rich_text(RichText::new(&base, spans))
    }

    pub fn muted(&self, text: &str) -> Element {
        paragraph(text, 12.0, self.tokens.text_muted, 1.45)
    }

    pub fn mono(&self, text: &str) -> Element {
        let mut line = paragraph(text, 11.5, self.tokens.text_secondary, 1.45);
        if let roger_layout::ElementKind::Text { style, .. } = &mut line.kind {
            style.font = FontKind::Mono;
        }
        line
    }

    pub fn mono_primary(&self, text: &str) -> Element {
        let mut line = paragraph(text, 11.5, self.tokens.text_primary, 1.45);
        if let roger_layout::ElementKind::Text { style, .. } = &mut line.kind {
            style.font = FontKind::Mono;
        }
        line
    }

    pub fn status(&self, text: &str, color: Color) -> Element {
        paragraph(text, 12.0, color, 1.4)
            .with_role(Role::Status)
            .with_label(text)
    }

    pub fn error(&self, text: &str) -> Element {
        self.banner_simple(Tone::Danger, text, None)
    }

    pub fn form_error(&self, form: &str, error: &FormError) -> Element {
        match error {
            FormError::Invalid(text) => {
                self.error(text).with_test_id(format!("form-invalid-{form}"))
            }
            FormError::Failed(text) => self.error(text),
        }
    }

    pub fn badge(&self, text: impl Into<String>, tone: Tone) -> Element {
        self.pill_badge(text, tone, false)
    }

    pub fn outline_pill_badge(&self, text: impl Into<String>, mono: bool) -> Element {
        self.pill_badge(text, Tone::Neutral, mono)
            .with_border(Border::new(1.0, self.tokens.border_subtle))
    }

    pub fn pill_badge(&self, text: impl Into<String>, tone: Tone, mono: bool) -> Element {
        let text = text.into();
        let bg = tone_soft_bg(tone, self.tokens);
        let fg = tone_fg(tone, self.tokens);
        let style = TextStyle {
            font: if mono { FontKind::Mono } else { FontKind::Sans },
            size: 10.0,
            weight: FontWeight::Medium,
            line_height: 1.4,
            color: fg,
            align: TextAlign::Left,
            wrap: false,
        };
        Element::row(Role::Badge)
            .with_label(text.clone())
            .with_style(
                LayoutStyle::row()
                    .h(16.0)
                    .px(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_background(bg)
            .with_radius(999.0)
            .child(Element::text(text, style).ellipsis())
    }

    pub fn status_badge(&self, tone: Tone, text: impl Into<String>) -> Element {
        let text = text.into();
        let bg = tone_soft_bg(tone, self.tokens);
        let fg = tone_fg(tone, self.tokens);
        let lead = match tone {
            Tone::Success => Element::icon(IconKind::CheckCircle2, fg, 11.0),
            Tone::Danger => Element::icon(IconKind::AlertCircle, fg, 11.0),
            _ => Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(fg)
                .with_radius(3.0),
        };
        Element::row(Role::Badge)
            .with_label(text.clone())
            .with_style(
                LayoutStyle::row()
                    .h(18.0)
                    .px(6.0)
                    .gap(4.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_background(bg)
            .with_radius(999.0)
            .child(lead)
            .child(label(text, 11.0, FontWeight::Medium, fg).ellipsis())
    }

    pub fn banner_simple(&self, tone: Tone, text: &str, action: Option<Element>) -> Element {
        let fg = tone_fg(tone, self.tokens);
        let icon = match tone {
            Tone::Danger => IconKind::CircleAlert,
            Tone::Warning => IconKind::AlertTriangle,
            Tone::Success => IconKind::CircleCheck,
            _ => IconKind::Info,
        };
        row(8.0)
            .with_role(if tone == Tone::Danger {
                Role::Alert
            } else {
                Role::Status
            })
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 6.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(tone, self.tokens))
            .with_radius(self.tokens.radius_sm)
            .child(Element::icon(icon, fg, 14.0))
            .child(fill(0.0).child(paragraph(text, 12.0, self.tokens.text_primary, 1.45)))
            .children(action)
    }

    pub fn kbd(&self, text: &str, xs: bool) -> Element {
        let (h, min_w, px, size) = if xs {
            (14.0, 14.0, 3.0, 10.0)
        } else {
            (16.0, 16.0, 4.0, 10.5)
        };
        Element::row(Role::Region)
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .min_w(min_w)
                    .h(h)
                    .px(px)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(self.tokens.bg_surface_active)
            .with_radius(4.0)
            .child(label(
                text,
                size,
                FontWeight::Medium,
                self.tokens.text_secondary,
            ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "flat render/layout parameter list"
    )]
    pub fn btn_sized(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        size: BtnSize,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
        in_card: bool,
    ) -> Element {
        let tokens = self.tokens;
        let hovered = self.ctx.ui.is_hovered(id);
        let focused = self.ctx.ui.is_focused(id);
        let (h, px, gap, radius, font, icon_size) = match size {
            BtnSize::Xs => (22.0, 8.0, 4.0, tokens.radius_sm, 11.0, 11.0),
            BtnSize::Sm => (26.0, 10.0, 6.0, 7.0, 12.0, 12.0),
            BtnSize::Md => (30.0, 12.0, 6.0, tokens.radius_md, 12.5, 13.0),
        };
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
            ButtonVariant::Secondary if in_card => (
                if hovered {
                    mix(tokens.bg_elevated, tokens.text_primary, 0.05)
                } else {
                    tokens.bg_elevated
                },
                if hovered {
                    tokens.border_medium
                } else {
                    tokens.border_subtle
                },
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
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
                    Color::from_rgba8(0xa9, 0x1f, 0x24, 0xff)
                } else {
                    tokens.danger_fill
                },
                Color::TRANSPARENT,
                Color::WHITE,
            ),
        };
        let border = Border::new(1.0, base_border);
        let mut el = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .h(h)
                    .px(px)
                    .gap(gap)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_radius(radius)
            .with_border(border)
            .with_action(action.into())
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer);
        if bg.a > 0.0 {
            el = el.with_background(bg);
        }
        if let Some(icon) = icon {
            el = el.child(Element::icon(icon, fg, icon_size));
        }
        if !text.is_empty() {
            el = el.child(label(text, font, FontWeight::Medium, fg).ellipsis());
        }
        el
    }

    pub fn button(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        self.btn_sized(id, text, variant, BtnSize::Sm, icon, action, false)
    }

    pub fn card_button(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        self.btn_sized(id, text, variant, BtnSize::Sm, icon, action, true)
    }

    pub fn button_xs(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        self.btn_sized(id, text, variant, BtnSize::Xs, icon, action, false)
    }

    pub fn card_button_xs(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        self.btn_sized(id, text, variant, BtnSize::Xs, icon, action, true)
    }

    pub fn button_md(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        self.btn_sized(id, text, variant, BtnSize::Md, icon, action, false)
    }

    pub fn disabled_button_sized(
        &self,
        id: &str,
        text: &str,
        variant: ButtonVariant,
        size: BtnSize,
        in_card: bool,
    ) -> Element {
        let mut button = self.btn_sized(
            id,
            text,
            variant,
            size,
            None,
            UiAction::CloseSettings,
            in_card,
        );
        button.action = None;
        button
            .with_disabled(true)
            .with_focusable(false)
            .with_cursor(CursorKind::Default)
            .with_effects(0.5, 0.0, 0.0)
    }

    pub fn disabled_button(&self, id: &str, text: &str, variant: ButtonVariant) -> Element {
        self.disabled_button_sized(id, text, variant, BtnSize::Sm, false)
    }

    pub fn submit_button_icon(
        &self,
        id: &str,
        text: &str,
        busy_text: &str,
        icon: Option<IconKind>,
        busy: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        if busy {
            self.disabled_button_sized(id, busy_text, ButtonVariant::Primary, BtnSize::Md, false)
        } else {
            self.btn_sized(
                id,
                text,
                ButtonVariant::Primary,
                BtnSize::Md,
                icon,
                action,
                false,
            )
        }
    }

    pub fn modal_close_button(&self, id: &str, name: &str, action: impl Into<UiAction>) -> Element {
        let hovered = self.ctx.ui.is_hovered(id);
        let ink = if hovered {
            self.tokens.text_primary
        } else {
            self.tokens.text_secondary
        };
        let mut element = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w(28.0)
                    .h(28.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(self.tokens.radius_md)
            .with_action(action.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::X, ink, 16.0));
        if hovered {
            element = element.with_background(self.tokens.bg_surface_hover);
        }
        element
    }

    pub fn icon_button(
        &self,
        id: &str,
        name: &str,
        icon: IconKind,
        action: impl Into<UiAction>,
    ) -> Element {
        let hovered = self.ctx.ui.is_hovered(id);
        let ink = if hovered {
            self.tokens.text_primary
        } else {
            self.tokens.text_secondary
        };
        let mut element = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w(28.0)
                    .h(28.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(7.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(name)
            .child(Element::icon(icon, ink, 13.0));
        if hovered {
            element = element.with_background(self.tokens.bg_surface_hover);
        }
        self.ringed(element, id)
    }

    pub fn danger_icon_button(
        &self,
        id: &str,
        name: &str,
        icon: IconKind,
        action: impl Into<UiAction>,
    ) -> Element {
        let hovered = self.ctx.ui.is_hovered(id);
        let ink = if hovered {
            self.tokens.danger
        } else {
            self.tokens.text_secondary
        };
        let mut element = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w(28.0)
                    .h(28.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(7.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(name)
            .child(Element::icon(icon, ink, 13.0));
        if hovered {
            element = element.with_background(tone_soft_bg(Tone::Danger, self.tokens));
        }
        self.ringed(element, id)
    }

    pub fn surface_icon_button(
        &self,
        id: &str,
        name: &str,
        icon: IconKind,
        action: impl Into<UiAction>,
    ) -> Element {
        let hovered = self.ctx.ui.is_hovered(id);
        let bg = if hovered {
            mix(self.tokens.bg_elevated, self.tokens.text_primary, 0.05)
        } else {
            self.tokens.bg_elevated
        };
        let border = if hovered {
            self.tokens.border_medium
        } else {
            self.tokens.border_subtle
        };
        let ink = if hovered {
            self.tokens.text_strong
        } else {
            self.tokens.text_primary
        };
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w(30.0)
                    .h(30.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(7.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(name)
            .child(Element::icon(icon, ink, 13.0))
    }

    fn ringed(&self, element: Element, _id: &str) -> Element {
        element
    }

    pub fn switch(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(name)
            .with_style(LayoutStyle::row().shrink(0.0))
            .with_radius(9.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_checked(Some(checked))
            .with_cursor(CursorKind::Pointer)
            .child(switch_md(self.ctx.ui, id, checked, self.tokens))
    }

    pub fn switch_small(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(name)
            .with_style(LayoutStyle::row().shrink(0.0))
            .with_radius(8.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_checked(Some(checked))
            .with_cursor(CursorKind::Pointer)
            .child(switch_sm_animated(self.ctx.ui, id, checked, self.tokens))
    }

    pub fn disabled_switch(&self, id: &str, name: &str, checked: bool) -> Element {
        let mut switch = self.switch(id, name, checked, UiAction::CloseSettings);
        switch.action = None;
        switch
            .with_disabled(true)
            .with_focusable(false)
            .with_effects(0.5, 0.0, 0.0)
    }

    pub fn checkbox(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        action: impl Into<UiAction>,
    ) -> Element {
        let mut tick = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(15.0)
                    .h(15.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0)
            .with_border(Border::new(
                1.0,
                if checked {
                    self.tokens.accent_color
                } else {
                    self.tokens.border_medium
                },
            ));
        if checked {
            tick = tick
                .with_background(self.tokens.accent_color)
                .child(Element::icon(
                    IconKind::Check,
                    self.tokens.text_on_accent,
                    11.0,
                ));
        }
        let element = row(8.0)
            .with_role(Role::Switch)
            .with_body_tracking()
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .gap(8.0)
                    .min_h(19.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_radius(4.0)
            .with_action(action.into())
            .with_focusable(true)
            .with_checked(Some(checked))
            .with_cursor(CursorKind::Pointer)
            .child(tick)
            .child(
                Element::text(
                    name,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 12.5,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: self.tokens.text_secondary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                )
                .with_style(LayoutStyle::default().min_w(0.0).shrink(1.0)),
            );
        self.ringed(element, id)
    }

    pub fn segmented<V: PartialEq>(
        &self,
        id: &str,
        name: &str,
        options: Vec<(&str, V, UiAction)>,
        selected: &V,
    ) -> Element {
        let items = options
            .into_iter()
            .map(|(text, value, action)| Segment::new(text, value, action))
            .collect();
        self.segmented_rich(id, name, items, selected, false)
    }

    pub fn segmented_xs<V: PartialEq>(
        &self,
        id: &str,
        name: &str,
        options: Vec<(&str, V, UiAction)>,
        selected: &V,
    ) -> Element {
        let items = options
            .into_iter()
            .map(|(text, value, action)| Segment::new(text, value, action))
            .collect();
        self.segmented_rich(id, name, items, selected, true)
    }

    pub fn segmented_rich<V: PartialEq>(
        &self,
        id: &str,
        name: &str,
        options: Vec<Segment<V>>,
        selected: &V,
        xs: bool,
    ) -> Element {
        let tokens = self.tokens;
        let light = tokens.theme == ThemeMode::Light;
        let (track_r, seg_h, seg_px, seg_r, seg_gap, font) = if xs {
            (7.0, 22.0, 8.0, 5.0, 4.0, 11.0)
        } else {
            (9.0, 26.0, 10.0, 7.0, 5.0, 12.0)
        };
        let mut group = row(2.0)
            .with_test_id(id)
            .with_label(name)
            .with_background(tokens.bg_surface)
            .with_radius(track_r)
            .with_style(
                LayoutStyle::row()
                    .gap(2.0)
                    .p(2.0)
                    .wrapping()
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(0.0),
            )
            .arrow_navigation(true);
        for seg in options {
            let short = seg.label.split(',').next().unwrap_or(&seg.label);
            let option_id = format!("{id}-{}", short.to_lowercase().replace(' ', "-"));
            let on = seg.value == *selected;
            let ink = if on {
                tokens.text_strong
            } else if self.ctx.ui.is_hovered(&option_id) {
                tokens.text_primary
            } else {
                tokens.text_secondary
            };
            let has_aria = seg.aria_label.is_some();
            let accessible = seg.aria_label.unwrap_or_else(|| seg.label.clone());
            let mut choice = row(seg_gap)
                .with_role(Role::Button)
                .with_test_id(option_id.clone())
                .with_label(accessible.clone())
                .with_style(
                    LayoutStyle::row()
                        .h(seg_h)
                        .px(seg_px)
                        .gap(seg_gap)
                        .align(Align::Center)
                        .min_w(0.0)
                        .max_w_full(),
                )
                .with_radius(seg_r)
                .with_action(seg.action)
                .with_focusable(true)
                .with_selected(on)
                .with_checked(Some(on))
                .with_cursor(CursorKind::Pointer);
            if has_aria {
                choice = choice.with_tooltip(accessible);
            }
            if let Some(swatch) = seg.swatch {
                choice = choice.child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(10.0).h(10.0).shrink(0.0))
                        .with_background(swatch)
                        .with_border(Border::new(1.0, tokens.border_medium))
                        .with_radius(5.0),
                );
            }
            if let Some(dot) = seg.dot {
                choice = choice.child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(7.0).h(7.0).shrink(0.0))
                        .with_background(dot)
                        .with_radius(3.5),
                );
            }
            choice = choice.child(label(seg.label, font, FontWeight::Medium, ink).ellipsis());
            if on {
                choice = choice.with_background(if light {
                    Color::WHITE
                } else {
                    tokens.bg_surface_active
                });
                if light {
                    choice = choice.with_shadow(Shadow {
                        offset_x: 0.0,
                        offset_y: 1.0,
                        blur: 2.0,
                        spread: 0.0,
                        color: Color::rgba(0.0, 0.0, 0.0, 0.08),
                    });
                }
            }
            group = group.child(self.ringed(choice, &option_id));
        }
        group
    }

    pub fn select(
        &self,
        id: &str,
        name: &str,
        shown: &str,
        items: impl FnOnce() -> Vec<MenuItem>,
    ) -> Element {
        self.select_w(id, name, shown, 240.0, items)
    }

    pub fn select_w(
        &self,
        id: &str,
        name: &str,
        shown: &str,
        width: f32,
        items: impl FnOnce() -> Vec<MenuItem>,
    ) -> Element {
        let tokens = self.tokens;
        let list = format!("{id}-menu");
        let open_action = UiAction::Ui(UiCommand::TogglePopover {
            id: list.clone(),
            anchor: AnchorTo::Node(id.to_string()),
        });
        let open = self.ctx.ui.popovers.anchor(&list).is_some();
        let hovered = self.ctx.ui.is_hovered(id);
        let bg = if hovered || open {
            mix(tokens.bg_elevated, tokens.text_primary, 0.05)
        } else {
            tokens.bg_elevated
        };
        let border = if hovered || open {
            tokens.border_medium
        } else {
            tokens.border_subtle
        };
        let shown = if shown.is_empty() { "Default" } else { shown };
        let trigger = row(8.0)
            .with_role(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_value(shown)
            .with_style(
                LayoutStyle::row()
                    .w(width)
                    .max_w_full()
                    .h(30.0)
                    .padding(Edges::new(0.0, 8.0, 0.0, 10.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(7.0)
            .with_action(open_action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(
                label(shown, 12.5, FontWeight::Regular, tokens.text_primary)
                    .ellipsis()
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
            )
            .child(Element::icon(
                IconKind::ChevronDown,
                tokens.text_muted,
                13.0,
            ));
        // why: the list is only worth building while it is open.
        let panel = open.then(items).and_then(|items| {
            let menu_w = width.max(260.0);
            popover(
                self.ctx.ui,
                &list,
                Placement {
                    side: Side::Bottom,
                    align: Align::End,
                    offset: 4.0,
                },
                tokens,
                || {
                    let any_active = items.iter().any(|item| {
                        self.ctx.ui.is_hovered(&item.id)
                            || (self.ctx.ui.shows_ring() && self.ctx.ui.is_focused(&item.id))
                    });
                    let mut rows =
                        column(1.0).with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0));
                    for item in items {
                        let chosen = item.checked == Some(true);
                        let active = self.ctx.ui.is_hovered(&item.id)
                            || (self.ctx.ui.shows_ring() && self.ctx.ui.is_focused(&item.id))
                            || (!any_active && chosen);
                        let tick_color = if chosen {
                            tokens.accent_text
                        } else {
                            Color::TRANSPARENT
                        };
                        let mut text_col = fill(1.0).child(
                            label(&item.label, 12.5, FontWeight::Medium, tokens.text_primary)
                                .ellipsis(),
                        );
                        if let Some(desc) = &item.hint {
                            text_col =
                                text_col.child(paragraph(desc, 11.5, tokens.text_secondary, 1.35));
                        }
                        let mut opt = row(6.0)
                            .with_role(Role::MenuItem)
                            .with_test_id(item.id.clone())
                            .with_label(item.label.clone())
                            .with_style(
                                LayoutStyle::row()
                                    .w_full()
                                    .padding(Edges::new(6.0, 8.0, 6.0, 4.0))
                                    .gap(6.0)
                                    .align(Align::Start)
                                    .shrink(0.0),
                            )
                            .with_radius(tokens.radius_md)
                            .with_action(item.action)
                            .with_focusable(!item.disabled)
                            .with_disabled(item.disabled)
                            .with_checked(item.checked)
                            .with_cursor(if item.disabled {
                                CursorKind::Default
                            } else {
                                CursorKind::Pointer
                            })
                            .child(
                                Element::row(Role::Region)
                                    .with_style(
                                        LayoutStyle::row()
                                            .w(16.0)
                                            .h(18.0)
                                            .align(Align::Center)
                                            .justify(Justify::Center)
                                            .shrink(0.0),
                                    )
                                    .child(Element::icon(IconKind::Check, tick_color, 13.0)),
                            )
                            .child(text_col);
                        if active {
                            opt = opt.with_background(tokens.bg_surface_hover);
                        }
                        rows = rows.child(opt);
                    }
                    scroll_area(self.ctx.ui, &format!("{list}-scroll"), tokens)
                        .with_role(Role::Menu)
                        .with_label(name)
                        .arrow_navigation(false)
                        .with_style(LayoutStyle::column().w(menu_w).max_h(320.0).p(4.0).clip())
                        .child(rows)
                },
            )
        });
        column(0.0)
            .with_style(
                LayoutStyle::column()
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(0.0),
            )
            .child(trigger)
            .children(panel)
    }

    pub fn field(&self, field: Field<'_>) -> Element {
        let focused = self.ctx.ui.is_focused(field.id);
        let hovered = self.ctx.ui.is_hovered(field.id);
        let border = if focused {
            Border::new(1.0, self.tokens.focus_ring)
        } else if hovered {
            Border::new(1.0, self.tokens.border_medium)
        } else {
            Border::new(1.0, self.tokens.border_subtle)
        };
        let single = field.rows <= 1;
        let input = text_field(
            self.ctx.ui,
            field.id,
            FieldProps {
                value: Some(match &field.value {
                    Some(value) => value,
                    None => self.state.settings_field(field.id),
                }),
                placeholder: field.placeholder,
                font: if field.mono {
                    FontKind::Mono
                } else {
                    FontKind::Sans
                },
                size: if field.mono && !single { 12.0 } else { 12.5 },
                align: if field.align_right {
                    TextAlign::Right
                } else {
                    TextAlign::Left
                },
                lines: field.rows..=if field.rows > 1 { field.rows * 2 } else { 1 },
                on_submit: field.submit,
                secrecy: field.secrecy,
                ..FieldProps::default()
            },
            self.tokens,
        )
        .with_label(field.label);
        let mut style = LayoutStyle::row()
            .px(10.0)
            .py(if single { 0.0 } else { 8.0 })
            .min_w(0.0)
            .grow(1.0)
            .shrink(1.0)
            .align(Align::Center);
        if single {
            style = style.h(30.0);
        }
        Element::row(Role::Region)
            .with_style(style)
            .with_background(self.tokens.bg_elevated)
            .with_border(border)
            .with_radius(7.0)
            .child(input)
    }

    pub fn form_row(&self, name: &str, control: Element) -> Element {
        if self.ctx.is_compact() {
            return column(4.0)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(4.0)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(
                    label(
                        name,
                        12.5,
                        FontWeight::Regular,
                        self.tokens.text_secondary,
                    )
                    .ellipsis(),
                )
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_w(0.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .child(control),
                );
        }
        row(12.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(12.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                column(0.0)
                    .with_style(LayoutStyle::column().w(140.0).shrink(0.0))
                    .child(
                        label(
                            name,
                            12.5,
                            FontWeight::Regular,
                            self.tokens.text_secondary,
                        )
                        .ellipsis(),
                    ),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .grow(1.0)
                            .shrink(1.0)
                            .min_w(0.0)
                            .align(Align::Center),
                    )
                    .child(control),
            )
    }

    pub fn setting(&self, entry: &str, control: Element) -> Element {
        let entry = super::search::entry(entry);
        self.setting_custom(entry.label, entry.description, control, false)
    }

    pub fn setting_custom(
        &self,
        title: &str,
        description: &str,
        control: Element,
        in_card: bool,
    ) -> Element {
        self.setting_custom_desc(title, self.detail(description), control, in_card)
    }

    pub fn setting_custom_desc(
        &self,
        title: &str,
        description: Element,
        control: Element,
        in_card: bool,
    ) -> Element {
        let pad = if in_card { 10.0 } else { 12.0 };
        if self.ctx.is_compact() {
            return column(8.0)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(8.0)
                        .py(pad)
                        .align(Align::Start)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(
                    column(2.0)
                        .with_style(
                            LayoutStyle::column()
                                .w_full()
                                .gap(2.0)
                                .min_w(0.0)
                                .shrink(0.0),
                        )
                        .child(self.title(title))
                        .child(description),
                )
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_w(0.0)
                                .max_w_full()
                                .align(Align::Center)
                                .wrapping()
                                .shrink(0.0),
                        )
                        .child(control),
                );
        }
        row(16.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(12.0)
                    .py(pad)
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .wrapping()
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                column(2.0)
                    .with_style(
                        LayoutStyle::column()
                            .gap(2.0)
                            .grow(1.0)
                            .shrink(1.0)
                            .min_w(160.0)
                            .max_w_full(),
                    )
                    .child(self.title(title))
                    .child(description),
            )
            .child(control)
    }

    pub fn rows(&self, items: Vec<Element>) -> Element {
        let mut col = column(0.0).with_style(LayoutStyle::column().w_full().shrink(0.0));
        for (i, item) in items.into_iter().enumerate() {
            if i > 0 {
                col = col.child(divider(self.tokens));
            }
            col = col.child(item);
        }
        col
    }

    pub fn card(&self, id: &str) -> Element {
        column(10.0)
            .with_test_id(id)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(14.0, 12.0))
                    .gap(10.0)
                    .shrink(0.0),
            )
            .with_background(self.tokens.bg_surface)
            .with_radius(10.0)
    }

    pub fn card_header(&self, icon: IconKind, title: &str, actions: Vec<Element>) -> Element {
        self.card_header_titled(
            icon,
            self.text_lh(
                title,
                13.5,
                FontWeight::SemiBold,
                1.45,
                self.tokens.text_strong,
            )
            .ellipsis(),
            Vec::new(),
            actions,
        )
    }

    pub fn card_header_desc(
        &self,
        icon: IconKind,
        title: &str,
        description: &str,
        actions: Vec<Element>,
    ) -> Element {
        let icon_el = Element::icon(icon, self.tokens.text_strong, 14.0);
        let title_block = if description.len() > 82 {
            column(7.0)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(7.0)
                        .align(Align::Start)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(icon_el)
                .child(
                    column(2.0)
                        .with_style(
                            LayoutStyle::column()
                                .w_full()
                                .gap(2.0)
                                .min_w(0.0)
                                .shrink(0.0),
                        )
                        .child(self.title(title))
                        .child(self.detail(description)),
                )
        } else {
            let text_col = fill(2.0)
                .child(self.title(title))
                .child(self.detail(description));
            row(7.0)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .max_w_full()
                        .gap(7.0)
                        .align(Align::Center),
                )
                .child(icon_el)
                .child(text_col)
        };
        if !actions.is_empty() && description.len() > 45 {
            return column(8.0)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(8.0)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(title_block)
                .child(wrapping_row(8.0).children(actions));
        }
        let mut outer = row(8.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .wrapping()
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(title_block);
        if !actions.is_empty() {
            outer = outer.child(wrapping_row(8.0).children(actions));
        }
        outer
    }

    pub fn card_header_titled(
        &self,
        icon: IconKind,
        title: Element,
        badges: Vec<Element>,
        actions: Vec<Element>,
    ) -> Element {
        let left = wrapping_row(7.0)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .gap(7.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .max_w_full(),
                    )
                    .child(Element::icon(icon, self.tokens.text_strong, 15.0))
                    .child(title),
            )
            .children(badges);
        let mut header = split_wrapping_row(7.0);
        header.style.flex_shrink = 0.0;
        header = header.child(left);
        if !actions.is_empty() {
            header = header.child(wrapping_row(6.0).children(actions));
        }
        header
    }

    pub fn empty_with_icon(
        &self,
        id: &str,
        icon: Option<IconKind>,
        title: &str,
        text: Option<&str>,
    ) -> Element {
        let mut empty = column(4.0).with_test_id(id).with_label(title).with_style(
            LayoutStyle::column()
                .w_full()
                .gap(4.0)
                .py(12.0)
                .px(8.0)
                .align(Align::Center)
                .shrink(0.0),
        );
        if let Some(icon) = icon {
            empty = empty.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w(28.0)
                            .h(28.0)
                            .margin(Edges::new(0.0, 0.0, 2.0, 0.0))
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_background(self.tokens.bg_surface)
                    .with_radius(self.tokens.radius_sm)
                    .child(Element::icon(icon, self.tokens.text_muted, 16.0)),
            );
        }
        empty = empty.child(Element::text(
            title,
            TextStyle {
                font: FontKind::Sans,
                size: 13.0,
                weight: FontWeight::SemiBold,
                line_height: 1.45,
                color: self.tokens.text_primary,
                align: TextAlign::Center,
                wrap: true,
            },
        ));
        if let Some(text) = text {
            empty = empty.child(
                Element::text(
                    text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.5,
                        color: self.tokens.text_secondary,
                        align: TextAlign::Center,
                        wrap: true,
                    },
                )
                .with_style(LayoutStyle::default().max_w(272.0)),
            );
        }
        empty
    }

    pub fn confirming(&self, key: &str) -> bool {
        self.state.features.settings.draft.confirming.as_deref() == Some(key)
    }

    pub fn confirm_bar(
        &self,
        id: &str,
        question: &str,
        confirm: &str,
        action: impl Into<UiAction>,
    ) -> Element {
        row(8.0)
            .with_role(Role::Dialog)
            .with_test_id(id)
            .with_label(question)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .padding(Edges::new(5.0, 6.0, 5.0, 8.0))
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .with_background(tone_soft_bg(Tone::Danger, self.tokens))
            .with_radius(self.tokens.radius_sm)
            .child(fill(0.0).child(Element::text(
                question,
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.0,
                    weight: FontWeight::Medium,
                    line_height: 1.4,
                    color: self.tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )))
            .child(self.card_button_xs(
                &format!("{id}-cancel"),
                "Cancel",
                ButtonVariant::Secondary,
                None,
                SettingsAction::Confirm(None),
            ))
            .child(self.button_xs(
                &format!("{id}-confirm"),
                confirm,
                ButtonVariant::Danger,
                None,
                action,
            ))
    }
}
