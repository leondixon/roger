use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Color, CursorKind, Edges, FontWeight, IconKind, ObjectFit, ResolvedTokens, Role,
    Size, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{label, popover, scroll_area, spacer};
use roger_layout::{Align, Dim, Element, LayoutStyle, Placement, Side};
use roger_state::logic::integrations::models::{
    ModelBrand, ModelOptionGroup, SideChatEffortPicker, SideChatModelOption,
};

const CLAUDE_DARK_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><g fill='%23d97757'>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(0 12 12)'/>\
<rect x='11' y='3' width='2' height='9' rx='1' transform='rotate(34 12 12)'/>\
<rect x='11' y='2' width='2' height='10' rx='1' transform='rotate(60 12 12)'/>\
<rect x='11' y='3.4' width='2' height='8.6' rx='1' transform='rotate(94 12 12)'/>\
<rect x='11' y='1.6' width='2' height='10.4' rx='1' transform='rotate(120 12 12)'/>\
<rect x='11' y='2.8' width='2' height='9.2' rx='1' transform='rotate(154 12 12)'/>\
<rect x='11' y='1.8' width='2' height='10.2' rx='1' transform='rotate(180 12 12)'/>\
<rect x='11' y='3.2' width='2' height='8.8' rx='1' transform='rotate(214 12 12)'/>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(240 12 12)'/>\
<rect x='11' y='2.9' width='2' height='9.1' rx='1' transform='rotate(274 12 12)'/>\
<rect x='11' y='2.2' width='2' height='9.8' rx='1' transform='rotate(300 12 12)'/>\
<rect x='11' y='3.3' width='2' height='8.7' rx='1' transform='rotate(334 12 12)'/>\
<circle cx='12' cy='12' r='2.2'/></g></svg>";

const CLAUDE_LIGHT_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><g fill='%23c86443'>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(0 12 12)'/>\
<rect x='11' y='3' width='2' height='9' rx='1' transform='rotate(34 12 12)'/>\
<rect x='11' y='2' width='2' height='10' rx='1' transform='rotate(60 12 12)'/>\
<rect x='11' y='3.4' width='2' height='8.6' rx='1' transform='rotate(94 12 12)'/>\
<rect x='11' y='1.6' width='2' height='10.4' rx='1' transform='rotate(120 12 12)'/>\
<rect x='11' y='2.8' width='2' height='9.2' rx='1' transform='rotate(154 12 12)'/>\
<rect x='11' y='1.8' width='2' height='10.2' rx='1' transform='rotate(180 12 12)'/>\
<rect x='11' y='3.2' width='2' height='8.8' rx='1' transform='rotate(214 12 12)'/>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(240 12 12)'/>\
<rect x='11' y='2.9' width='2' height='9.1' rx='1' transform='rotate(274 12 12)'/>\
<rect x='11' y='2.2' width='2' height='9.8' rx='1' transform='rotate(300 12 12)'/>\
<rect x='11' y='3.3' width='2' height='8.7' rx='1' transform='rotate(334 12 12)'/>\
<circle cx='12' cy='12' r='2.2'/></g></svg>";

const GEMINI_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'>\
<defs><linearGradient id='g' x1='0' y1='24' x2='24' y2='0' gradientUnits='userSpaceOnUse'>\
<stop offset='0' stop-color='%231c7dff'/><stop offset='0.55' stop-color='%236f7cf6'/><stop offset='1' stop-color='%23c084fc'/>\
</linearGradient></defs>\
<path fill='url(%23g)' d='M12 0C12 6.63 17.37 12 24 12C17.37 12 12 17.37 12 24C12 17.37 6.63 12 0 12C6.63 12 12 6.63 12 0Z'/></svg>";

pub fn brand_logo(brand: ModelBrand, size: f32, tokens: &ResolvedTokens) -> Option<Element> {
    let source = match brand {
        ModelBrand::Claude => match tokens.theme {
            ThemeMode::Dark => CLAUDE_DARK_SVG,
            ThemeMode::Light => CLAUDE_LIGHT_SVG,
        },
        ModelBrand::Gemini => GEMINI_SVG,
        _ => return None,
    };
    Some(
        Element::image(source, Size::new(size, size), ObjectFit::Contain)
            .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0)),
    )
}

pub fn side_chat_model_popover(
    ctx: &RenderCtx<'_>,
    menu_id: &str,
    options: Vec<SideChatModelOption>,
    current: &str,
    option_id: impl Fn(&str) -> String,
    pick_action: impl Fn(String) -> UiAction,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let placement = Placement {
        side: Side::Top,
        align: Align::Start,
        offset: 4.0,
    };
    popover(ctx.ui, menu_id, placement, tokens, || {
        let mut children = Vec::with_capacity(options.len() + 6);
        let mut group: Option<ModelOptionGroup> = None;
        for option in options {
            if group.is_some_and(|prev| prev != option.group) {
                children.push(
                    Element::container(Role::Separator)
                        .with_style(
                            LayoutStyle::default()
                                .w_full()
                                .h(1.0)
                                .margin(Edges::xy(6.0, 4.0))
                                .shrink(0.0),
                        )
                        .with_background(tokens.border_subtle),
                );
            }
            if group != Some(option.group) {
                group = Some(option.group);
                if option.group != ModelOptionGroup::Presets {
                    children.push(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w_full()
                                    .padding(Edges::new(4.0, 8.0, 2.0, 8.0))
                                    .shrink(0.0),
                            )
                            .child(
                                label(
                                    option.group.label().to_uppercase(),
                                    10.0,
                                    FontWeight::SemiBold,
                                    tokens.text_muted,
                                )
                                .with_letter_spacing_em(0.04),
                            ),
                    );
                }
            }
            let id = option_id(&option.value);
            let selected = option.value.eq_ignore_ascii_case(current.trim());
            let active = ctx.is_hovered(&id)
                || ctx.is_focused(&id)
                || ctx.ui.popovers.highlighted() == Some(id.as_str());
            let spoken = match &option.subtitle {
                Some(subtitle) if *subtitle != option.label => {
                    format!("{} · {subtitle}", option.label)
                }
                _ => option.label.clone(),
            };
            let mut text_col = Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(1.0))
                .child(
                    label(
                        option.label.clone(),
                        11.5,
                        if selected {
                            FontWeight::SemiBold
                        } else {
                            FontWeight::Regular
                        },
                        if active {
                            tokens.text_strong
                        } else {
                            tokens.text_primary
                        },
                    )
                    .ellipsis(),
                );
            if let Some(subtitle) = &option.subtitle {
                if *subtitle != option.label {
                    text_col = text_col.child(
                        label(subtitle.clone(), 10.5, FontWeight::Regular, tokens.text_muted)
                            .ellipsis(),
                    );
                }
            }
            let main = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Center),
                )
                .children(brand_logo(option.brand, 12.0, tokens))
                .child(text_col);
            let mut row = Element::row(Role::MenuItem)
                .with_test_id(id)
                .with_label(spoken)
                .with_action(pick_action(option.value))
                .with_focusable(true)
                .with_checked(Some(selected))
                .with_cursor(CursorKind::Pointer)
                .with_radius(tokens.radius_sm)
                .with_background(if active {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .gap(10.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(main)
                .child(spacer());
            if selected {
                row = row.child(Element::icon(IconKind::Check, tokens.accent_color, 13.0));
            }
            children.push(row);
        }
        let mut list = scroll_area(ctx.ui, menu_id, tokens)
            .with_role(Role::Menu)
            .with_label("Choose model")
            .with_style(
                LayoutStyle::column()
                    .min_w(260.0)
                    .max_w(340.0)
                    .p(4.0)
                    .gap(1.0)
                    .clip(),
            )
            .arrow_navigation(false)
            .children(children);
        list.style.max_height = Dim::Px(300.0);
        list
    })
}

pub fn side_chat_effort_controls(
    ctx: &RenderCtx<'_>,
    button_id: &str,
    menu_id: &str,
    option_prefix: &str,
    picker: &SideChatEffortPicker,
    disabled: bool,
    pick_action: impl Fn(String) -> UiAction,
) -> Vec<Element> {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(button_id);
    let open = ctx.ui.popovers.anchor(menu_id).is_some();
    let fg = if hovered || open {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(button_id)
        .with_label(format!("Reasoning: {}", picker.current.label()))
        .with_tooltip(format!("Reasoning effort: {}", picker.current.label()))
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: menu_id.into(),
            anchor: AnchorTo::Node(button_id.into()),
        }))
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(ctx.is_focused(button_id))
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(7.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            picker.current.label(),
            11.0,
            FontWeight::Medium,
            fg,
        ))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0));
    if hovered || open {
        button = button.with_background(tokens.bg_surface_hover);
    }
    if disabled {
        button = button.with_effects(0.5, 0.0, 0.0);
    }
    let mut elements = vec![button];
    if !open {
        return elements;
    }
    let placement = Placement {
        side: Side::Top,
        align: Align::Start,
        offset: 4.0,
    };
    if let Some(menu) = popover(ctx.ui, menu_id, placement, tokens, || {
        let mut children = Vec::with_capacity(picker.options.len());
        for option in &picker.options {
            let id = format!("{option_prefix}-{}", option.effort.as_str());
            let selected = option.effort == picker.current;
            let active = ctx.is_hovered(&id)
                || ctx.is_focused(&id)
                || ctx.ui.popovers.highlighted() == Some(id.as_str());
            let mut row = Element::row(Role::MenuItem)
                .with_test_id(id)
                .with_label(option.effort.label())
                .with_action(pick_action(option.value.clone()))
                .with_focusable(true)
                .with_checked(Some(selected))
                .with_cursor(CursorKind::Pointer)
                .with_radius(tokens.radius_sm)
                .with_background(if active {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .gap(10.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(label(
                    option.effort.label(),
                    11.5,
                    if selected {
                        FontWeight::SemiBold
                    } else {
                        FontWeight::Regular
                    },
                    if active {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                ))
                .child(spacer());
            if selected {
                row = row.child(Element::icon(IconKind::Check, tokens.accent_color, 13.0));
            }
            children.push(row);
        }
        Element::column(Role::Menu)
            .with_label("Choose reasoning effort")
            .with_style(LayoutStyle::column().min_w(136.0).p(4.0).gap(1.0))
            .children(children)
    }) {
        elements.push(menu);
    }
    elements
}
