use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, Edges, FontKind, FontWeight, IconKind, ResolvedTokens, Role, TextAlign,
    TextStyle, UiAction,
};
use roger_kit::{popover, scroll_area, spacer};
use roger_layout::{Align, Element, LayoutStyle, Placement};
use roger_protocol::{
    format_routing_badge, OrchTask, RoutingBadgeParts, RoutingSlot, WorkTypeEntry,
};
use roger_state::logic::threads::routing_feedback::{
    format_task_routing_badge, task_routing_badge_parts,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeSize {
    Compact,
    Regular,
}

impl BadgeSize {
    fn font_size(self) -> f32 {
        match self {
            Self::Compact => 9.5,
            Self::Regular => 11.0,
        }
    }

    fn chip_padding(self) -> Edges {
        match self {
            Self::Compact => Edges::xy(4.0, 0.5),
            Self::Regular => Edges::xy(5.0, 1.0),
        }
    }

    fn gap(self) -> f32 {
        match self {
            Self::Compact => 3.0,
            Self::Regular => 4.0,
        }
    }
}

pub fn slot_chip_colors(slot: RoutingSlot, tokens: &ResolvedTokens) -> (Color, Color) {
    roger_tokens::slot_colors(tokens.theme, slot.as_str())
        .map(|c| (c.fg, c.bg))
        .unwrap_or((tokens.accent_text, tokens.accent_soft))
}

fn builtin_work_type_default_slot(slug: &str) -> Option<RoutingSlot> {
    static MAP: std::sync::OnceLock<std::collections::HashMap<String, RoutingSlot>> =
        std::sync::OnceLock::new();
    let map = MAP.get_or_init(|| {
        roger_protocol::builtin_work_types()
            .into_iter()
            .map(|entry| (entry.slug, entry.default_slot))
            .collect()
    });
    map.get(slug).copied()
}

pub fn work_type_color(
    work_type: &str,
    usual_slot: Option<RoutingSlot>,
    tokens: &ResolvedTokens,
) -> Color {
    let slot = builtin_work_type_default_slot(work_type.trim()).or(usual_slot);
    roger_tokens::work_type_color(tokens.theme, work_type, slot.map(RoutingSlot::as_str))
        .unwrap_or(tokens.text_muted)
}

pub fn slot_chip(slot: RoutingSlot, tokens: &ResolvedTokens, size: BadgeSize) -> Element {
    let (fg, bg) = slot_chip_colors(slot, tokens);
    let font_size = match size {
        BadgeSize::Compact => 9.0,
        BadgeSize::Regular => 10.5,
    };
    Element::row(Role::Badge)
        .with_label(slot.as_str())
        .with_style(
            LayoutStyle::row()
                .padding(size.chip_padding())
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(4.0)
        .child(
            Element::text(
                slot.as_str(),
                TextStyle {
                    font: FontKind::Sans,
                    size: font_size,
                    weight: FontWeight::SemiBold,
                    line_height: 1.25,
                    color: fg,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
}

pub fn work_type_text(
    work_type: &str,
    usual_slot: Option<RoutingSlot>,
    tokens: &ResolvedTokens,
    font_size: f32,
    mono: bool,
) -> Element {
    let color = work_type_color(work_type, usual_slot, tokens);
    Element::text(
        work_type,
        TextStyle {
            font: if mono { FontKind::Mono } else { FontKind::Sans },
            size: font_size,
            weight: FontWeight::Medium,
            line_height: 1.25,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    )
    .ellipsis()
}

pub fn classification_badge(
    parts: &RoutingBadgeParts,
    tokens: &ResolvedTokens,
    size: BadgeSize,
) -> Element {
    let font_size = size.font_size();
    let accessible = format_routing_badge(
        parts.slot,
        parts.work_type.as_deref(),
        &parts.model_label,
    );
    let mut row = Element::row(Role::Region)
        .with_label(accessible)
        .with_style(
            LayoutStyle::row()
                .gap(size.gap())
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        );
    if let Some(slot) = parts.slot {
        row = row.child(slot_chip(slot, tokens, size));
    }
    if let Some(wt) = parts.work_type.as_deref().filter(|w| !w.is_empty()) {
        row = row.child(work_type_text(
            wt,
            parts.work_type_usual_slot.or(parts.slot),
            tokens,
            font_size,
            false,
        ));
    }
    if !parts.model_label.is_empty() {
        let model_text = if parts.slot.is_some() || parts.work_type.is_some() {
            format!("→ {}", parts.model_label)
        } else {
            parts.model_label.clone()
        };
        let mut model_el = Element::text(
            model_text,
            TextStyle {
                font: FontKind::Sans,
                size: font_size,
                weight: FontWeight::Regular,
                line_height: 1.25,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        )
        .ellipsis();
        model_el.style.flex_shrink = 1.0;
        model_el.style.min_width = roger_layout::Dim::Px(0.0);
        row = row.child(model_el);
    }
    row
}

pub fn task_classification_badge(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    size: BadgeSize,
) -> Option<(Element, String, RoutingBadgeParts)> {
    let models = ctx.state.features.settings.models.as_ref();
    let plain = format_task_routing_badge(task, models);
    if plain.is_empty() {
        return None;
    }
    let parts = task_routing_badge_parts(task, ctx.state.settings.as_ref(), models);
    let badge = classification_badge(&parts, ctx.tokens, size);
    Some((badge, plain, parts))
}

pub fn badge_extra_width(parts: &RoutingBadgeParts) -> f32 {
    let mut extra = 0.0;
    if parts.slot.is_some() {
        extra += 16.0;
    }
    if parts.work_type.is_some() {
        extra += 6.0;
    }
    extra
}

pub fn work_type_menu_popover(
    ctx: &RenderCtx<'_>,
    menu_id: &str,
    placement: Placement,
    entries: Vec<WorkTypeEntry>,
    selected_slug: Option<&str>,
    item_id_prefix: &str,
    on_pick: impl Fn(String) -> UiAction,
) -> Option<Element> {
    let tokens = ctx.tokens;
    popover(ctx.ui, menu_id, placement, tokens, || {
        let mut list = scroll_area(ctx.ui, &format!("{menu_id}-scroll"), tokens)
            .with_role(Role::Menu)
            .with_label("Work types")
            .with_style(LayoutStyle::column().w_full().max_h(280.0).clip());
        for entry in entries {
            let item_id = format!("{item_id_prefix}-{}", entry.slug);
            let selected = selected_slug == Some(entry.slug.as_str());
            let active = ctx.is_hovered(&item_id) || ctx.is_focused(&item_id);
            let mut row = Element::row(Role::MenuItem)
                .with_test_id(item_id)
                .with_label(format!("{} ({})", entry.slug, entry.default_slot.as_str()))
                .with_checked(Some(selected))
                .with_action(on_pick(entry.slug.clone()))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_tooltip(entry.description.clone())
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .px(8.0)
                        .py(5.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0)
                        .clip(),
                )
                .with_radius(tokens.radius_sm);
            if active {
                row = row.with_background(tokens.bg_surface_hover);
            }
            row = row
                .child(Element::icon(
                    IconKind::Check,
                    if selected {
                        tokens.accent_text
                    } else {
                        Color::TRANSPARENT
                    },
                    10.0,
                ))
                .child(work_type_text(
                    &entry.slug,
                    Some(entry.default_slot),
                    tokens,
                    11.0,
                    true,
                ))
                .child(spacer())
                .child(slot_chip(entry.default_slot, tokens, BadgeSize::Compact));
            list = list.child(row);
        }
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w(290.0).p(4.0))
            .child(list)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{AccentName, ThemeMode};

    #[test]
    fn work_type_color_stays_consistent_across_all_slots() {
        let bundle = roger_tokens::TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let default_color = work_type_color("feature_spec", Some(RoutingSlot::Hard), &tokens);
        assert_eq!(
            work_type_color("feature_spec", Some(RoutingSlot::Medium), &tokens),
            default_color
        );
        assert_eq!(
            work_type_color("feature_spec", Some(RoutingSlot::Easy), &tokens),
            default_color
        );
        assert_eq!(work_type_color("feature_spec", None, &tokens), default_color);

        let custom_hard = work_type_color("custom_work_type", Some(RoutingSlot::Hard), &tokens);
        let (hard_fg, _) = slot_chip_colors(RoutingSlot::Hard, &tokens);
        assert_eq!(custom_hard, hard_fg);
    }
}
