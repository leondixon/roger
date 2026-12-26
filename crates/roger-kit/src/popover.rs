//! Popovers, menus and tooltips. They are drawn above everything, flip when they don't fit, and
//! close on Escape or an outside click. The toolkit remembers which are open.
//!
//! ```ignore
//! let menu = UiCommand::TogglePopover { id: "sort".into(), anchor: AnchorTo::Node("sort-btn".into()) };
//! button.with_action(UiAction::Ui(menu));
//! row.on_context(UiAction::Ui(UiCommand::OpenPopover { id: "row".into(), anchor: AnchorTo::Pointer }));
//!
//! root.children(menu(ctx.ui, "sort", Placement::default(), vec![
//!     MenuItem::new("sort-new", "Newest first", UiAction::Custom("new".into())).checked(true),
//! ], tokens))
//! ```
//!
//! For a completion list under a text field use [`completions`]: focus stays in the field while
//! arrows, Enter and Tab work the list. Tooltips are `element.with_tooltip("text")`; mount
//! [`tooltip_layer`] once at the root.

use crate::primitives::label;
use crate::{kbd_chip, Interaction};
use roger_core::{
    Anchor, Border, Color, CursorKind, Ease, Edges, FontWeight, IconKind, LayerKind,
    ResolvedTokens, Role, Shadow, UiAction, UiCommand,
};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement};
use serde::{Deserialize, Serialize};

/// Time the pointer must rest on an element before its tooltip shows.
pub(crate) const TOOLTIP_DELAY: f64 = 0.5;
pub(crate) const PREVIEW_DELAY: f64 = 0.13;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Popovers {
    pub(crate) open: Vec<(String, Anchor)>,
    pub(crate) highlighted: Option<String>,
    pub(crate) tooltip: Option<(String, String)>,
}

impl Popovers {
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
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 24.0,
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

/// A panel with any content. `None` while closed.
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
    pub icon: Option<IconKind>,
    pub hint: Option<String>,
    pub checked: Option<bool>,
    pub disabled: bool,
    pub danger: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>, action: UiAction) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            action,
            icon: None,
            hint: None,
            checked: None,
            disabled: false,
            danger: false,
        }
    }

    pub fn icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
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
    let ink = if item.disabled {
        tokens.text_muted
    } else if item.danger {
        tokens.danger
    } else {
        tokens.text_primary
    };
    let mut row = Element::row(Role::MenuItem)
        .with_test_id(item.id)
        .with_label(item.label.clone())
        .with_action(item.action)
        .with_focusable(true)
        .with_disabled(item.disabled)
        .with_checked(item.checked)
        .with_cursor(CursorKind::Default)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 5.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        );
    if active {
        row = row.with_background(tokens.text_primary.with_alpha(0.08));
    }
    if let Some(checked) = item.checked {
        let tick = if checked { ink } else { Color::TRANSPARENT };
        row = row.child(Element::icon(IconKind::Check, tick, 12.0));
    }
    if let Some(icon) = item.icon {
        row = row.child(Element::icon(icon, ink, 13.0));
    }
    row = row.child(
        label(item.label, 12.5, FontWeight::Regular, ink)
            .with_style(LayoutStyle::default().grow(1.0)),
    );
    if let Some(hint) = item.hint {
        row = row.child(kbd_chip(&hint, false, tokens));
    }
    row
}

fn menu_panel(
    ui: &Interaction,
    id: &str,
    items: Vec<MenuItem>,
    tokens: &ResolvedTokens,
) -> Element {
    crate::scroll_area(ui, id, tokens)
        .with_role(Role::Menu)
        .with_style(
            LayoutStyle::column()
                .min_w(180.0)
                .max_w(360.0)
                .p(4.0)
                .clip(),
        )
        .arrow_navigation(false)
        .children(items.into_iter().map(|item| menu_row(ui, item, tokens)))
}

/// Arrows and first letters move, Enter or Space runs the item and closes the menu.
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

/// A list driven from the focused field `field`, usually built from `EditorState::trigger`.
/// Each item's action should be an `InsertText` for the trigger's range.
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
    let tip = Element::row(Role::Tooltip)
        .with_test_id("tooltip")
        .with_label(text.clone())
        .with_style(LayoutStyle::row().max_w(320.0).padding(Edges::xy(8.0, 5.0)))
        .child(crate::paragraph(text, 11.5, tokens.text_primary, 1.35));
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
