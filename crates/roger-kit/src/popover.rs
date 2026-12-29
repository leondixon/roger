//! why: tooltips only show when [`tooltip_layer`] is mounted once at the root.

use crate::primitives::label;
use crate::{kbd_chip, Interaction};
use roger_core::{
    Anchor, Border, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind, LayerKind,
    ResolvedTokens, RichText, Role, Shadow, TextAlign, TextSpan, TextStyle, UiAction, UiCommand,
};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use serde::{Deserialize, Serialize};

pub(crate) const TOOLTIP_DELAY: f64 = 0.5;
pub(crate) const PREVIEW_DELAY: f64 = 0.13;
pub(crate) const PREVIEW_CLOSE_DELAY: f64 = 0.14;
pub(crate) const DOCK_HOVER_CLEAR_DELAY: f64 = 0.10;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Popovers {
    pub(crate) open: Vec<(String, Anchor)>,
    pub(crate) highlighted: Option<String>,
    pub(crate) tooltip: Option<(String, String)>,
}

impl Popovers {
    pub fn has_open(&self) -> bool {
        !self.open.is_empty()
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.anchor(id).is_some()
    }

    pub fn highlighted(&self) -> Option<&str> {
        self.highlighted.as_deref()
    }

    pub fn anchor(&self, id: &str) -> Option<&Anchor> {
        self.open.iter().find(|(o, _)| o == id).map(|(_, a)| a)
    }
}

fn surface(content: Element, tokens: &ResolvedTokens) -> Element {
    content
        .with_background(tokens.bg_elevated)
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
}

fn enter(ui: &Interaction, id: &str, el: Element) -> Element {
    let key = format!("popover:{id}");
    let shown = ui.motion.value(&key, 0.0);
    el.with_motion(key, 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (shown - 1.0) * 2.0)
}

pub fn preview_enter(ui: &Interaction, id: &str, el: Element) -> Element {
    let key = format!("preview:{id}");
    let shown = ui.motion.value(&key, 0.0);
    el.with_motion(key, 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (1.0 - shown) * 2.0)
}

pub fn popover(
    ui: &Interaction,
    id: &str,
    placement: Placement,
    tokens: &ResolvedTokens,
    content: impl FnOnce() -> Element,
) -> Option<Element> {
    let anchor = ui.popovers.anchor(id)?.clone();
    let panel = surface(content().with_test_id(id), tokens).with_layer(LayerSpec {
        kind: LayerKind::Popover,
        anchor: Some(anchor),
        placement,
        dismiss: Some(UiAction::Ui(UiCommand::ClosePopover { id: id.into() })),
        takes_focus: true,
        autofocus: None,
        inert: false,
    });
    Some(enter(ui, id, panel))
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    pub action: UiAction,
    pub context_action: Option<UiAction>,
    pub icon: Option<IconKind>,
    pub icon_color: Option<Color>,
    pub hint: Option<String>,
    pub plain_hint: bool,
    pub badge: Option<String>,
    pub tooltip: Option<String>,
    pub checked: Option<bool>,
    pub muted: bool,
    pub strikethrough: bool,
    pub disabled: bool,
    pub danger: bool,
    pub separator_before: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>, action: UiAction) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            action,
            context_action: None,
            icon: None,
            icon_color: None,
            hint: None,
            plain_hint: false,
            badge: None,
            tooltip: None,
            checked: None,
            muted: false,
            strikethrough: false,
            disabled: false,
            danger: false,
            separator_before: false,
        }
    }

    pub fn on_context(mut self, action: UiAction) -> Self {
        self.context_action = Some(action);
        self
    }

    pub fn icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_color(mut self, color: Color) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn plain_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self.plain_hint = true;
        self
    }

    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn separator_before(mut self) -> Self {
        self.separator_before = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub fn strikethrough(mut self, strikethrough: bool) -> Self {
        self.strikethrough = strikethrough;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

fn menu_row(ui: &Interaction, item: MenuItem, tokens: &ResolvedTokens) -> Element {
    let active = !item.disabled
        && (ui.is_focused(&item.id)
            || ui.is_hovered(&item.id)
            || ui.popovers.highlighted.as_deref() == Some(&item.id));
    let ink = if item.disabled || item.muted {
        tokens.text_muted
    } else if item.danger {
        tokens.danger
    } else {
        tokens.text_primary
    };
    let badge_id = format!("{}-badge", item.id);
    let mut row = Element::row(Role::MenuItem)
        .with_test_id(item.id)
        .with_label(item.label.clone())
        .with_action(item.action)
        .with_focusable(true)
        .with_disabled(item.disabled)
        .with_checked(item.checked)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .min_w(0.0)
                .max_w_full()
                .padding(Edges::xy(8.0, 6.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        );
    if let Some(context_action) = item.context_action {
        row = row.on_context(context_action);
    }
    if let Some(tooltip) = item.tooltip {
        row = row.with_tooltip(tooltip);
    }
    if active {
        row = row.with_background(tokens.bg_surface_hover);
    }
    if let Some(checked) = item.checked {
        let tick = if checked { ink } else { Color::TRANSPARENT };
        row = row.child(Element::icon(IconKind::Check, tick, 12.0));
    }
    if let Some(icon) = item.icon {
        let icon_ink = if item.disabled || item.muted {
            tokens.text_muted
        } else {
            item.icon_color.unwrap_or(ink)
        };
        row = row.child(Element::icon(icon, icon_ink, 13.0));
    }
    let text_el = if item.strikethrough {
        let style = TextStyle {
            font: FontKind::Sans,
            size: 12.0,
            weight: FontWeight::Regular,
            line_height: 1.35,
            color: ink,
            align: TextAlign::Left,
            wrap: false,
        };
        let mut span = TextSpan::new(item.label, &style);
        span.strike = true;
        Element::rich_text(RichText::new(&style, vec![span]))
            .ellipsis()
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
    } else {
        label(item.label, 12.0, FontWeight::Regular, ink)
            .ellipsis()
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
    };
    row = row.child(text_el);
    if let Some(badge_text) = item.badge {
        row = row.child(
            Element::row(Role::Badge)
                .with_test_id(badge_id)
                .with_label(badge_text.clone())
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(5.0, 1.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_active)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(4.0)
                .child(label(badge_text, 10.0, FontWeight::Medium, tokens.text_muted)),
        );
    }
    if let Some(hint) = item.hint {
        if item.plain_hint {
            row = row.child(
                crate::mono_line(hint, 10.0, tokens.text_muted)
                    .with_style(LayoutStyle::default().shrink(0.0)),
            );
        } else {
            row = row.child(kbd_chip(&hint, false, tokens));
        }
    }
    row
}

fn menu_panel(
    ui: &Interaction,
    id: &str,
    items: Vec<MenuItem>,
    tokens: &ResolvedTokens,
) -> Element {
    let mut children = Vec::with_capacity(items.len() + 2);
    for item in items {
        if item.separator_before {
            children.push(
                Element::container(Role::Separator)
                    .with_style(
                        LayoutStyle::default()
                            .w_full()
                            .h(1.0)
                            .margin(Edges::xy(4.0, 3.0))
                            .shrink(0.0),
                    )
                    .with_background(tokens.border_subtle),
            );
        }
        children.push(menu_row(ui, item, tokens));
    }
    crate::scroll_area(ui, id, tokens)
        .with_role(Role::Menu)
        .with_style(
            LayoutStyle::column()
                .min_w(196.0)
                .max_w(360.0)
                .p(4.0)
                .gap(1.0)
                .clip(),
        )
        .arrow_navigation(false)
        .children(children)
}

pub fn menu(
    ui: &Interaction,
    id: &str,
    placement: Placement,
    items: Vec<MenuItem>,
    tokens: &ResolvedTokens,
) -> Option<Element> {
    popover(ui, id, placement, tokens, || {
        menu_panel(ui, id, items, tokens)
    })
}

pub fn completions(
    ui: &Interaction,
    id: &str,
    field: &str,
    placement: Placement,
    items: Vec<MenuItem>,
    tokens: &ResolvedTokens,
) -> Option<Element> {
    if items.is_empty() || !ui.is_focused(field) {
        return None;
    }
    let panel = surface(menu_panel(ui, id, items, tokens), tokens).with_layer(LayerSpec {
        kind: LayerKind::Popover,
        anchor: Some(Anchor::Node(field.to_string())),
        placement,
        dismiss: Some(UiAction::Ui(UiCommand::DismissTrigger { id: field.into() })),
        takes_focus: false,
        autofocus: None,
        inert: false,
    });
    Some(enter(ui, id, panel))
}

pub fn tooltip_layer(ui: &Interaction, tokens: &ResolvedTokens) -> Option<Element> {
    let (anchor, text) = ui.popovers.tooltip.as_ref()?;
    let tip = Element::column(Role::Tooltip)
        .with_test_id("tooltip")
        .with_label(text.clone())
        .with_style(
            LayoutStyle::column()
                .max_w(320.0)
                .padding(Edges::xy(8.0, 5.0)),
        )
        .child(
            crate::paragraph(text, 11.5, tokens.text_primary, 1.35)
                .with_style(LayoutStyle::default().max_w(304.0)),
        );
    let layer = surface(tip, tokens)
        .with_radius(tokens.radius_sm)
        .with_layer(LayerSpec {
            kind: LayerKind::Tooltip,
            anchor: Some(Anchor::Node(anchor.clone())),
            placement: Placement {
                align: Align::Center,
                ..Placement::default()
            },
            dismiss: None,
            takes_focus: false,
            autofocus: None,
            inert: true,
        });
    Some(enter(ui, "tooltip", layer))
}
