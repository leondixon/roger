use super::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, LayerKind, NativeAction, ObjectFit,
    Role, ShellAction, Transform, UiAction,
};
use roger_kit::{label, spacer};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use roger_state::features::shell::{Lightbox, LIGHTBOX_IMAGE, LIGHTBOX_ZOOM_STEP};

const GLASS: Color = Color::rgba(30.0 / 255.0, 30.0 / 255.0, 34.0 / 255.0, 0.92);
const LIGHT_FG: Color = Color::rgb(228.0 / 255.0, 228.0 / 255.0, 231.0 / 255.0);
const ZOOM_FG: Color = Color::rgb(212.0 / 255.0, 212.0 / 255.0, 216.0 / 255.0);

// why: not `modal`, because the picture takes the whole window.
pub fn lightbox(ctx: &RenderCtx<'_>) -> Option<Element> {
    let lightbox = ctx.state.features.shell.lightbox.as_ref()?;
    let close = UiAction::from(ShellAction::CloseLightbox);
    let layer = LayerSpec {
        kind: LayerKind::Modal,
        anchor: None,
        placement: Placement::default(),
        dismiss: Some(close.clone()),
        takes_focus: true,
        autofocus: None,
        inert: false,
    };
    let backdrop = Element::column(Role::Region)
        .with_test_id("lightbox")
        .with_action(close)
        .with_focusable(false)
        .with_background(Color::rgba(0.0, 0.0, 0.0, 0.86))
        .with_style(
            LayoutStyle::column()
                .w(ctx.viewport.width)
                .h(ctx.viewport.height),
        )
        .with_layer(layer)
        .child(card(ctx, lightbox));
    Some(backdrop)
}

fn card(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let (index, count) = lightbox.position();
    let mut middle = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .grow(1.0)
            .gap(12.0)
            .align(Align::Center),
    );
    if count > 1 {
        middle = middle.child(step_button(ctx, "lightbox-previous", -1));
    }
    middle = middle.child(stage(ctx, lightbox));
    if count > 1 {
        middle = middle.child(step_button(ctx, "lightbox-next", 1));
    }

    let mut caption = pill().child(label(
        lightbox.current().original_name.clone(),
        13.0,
        FontWeight::Regular,
        ZOOM_FG,
    ));
    if count > 1 {
        caption = caption.child(label(
            format!("{} / {count}", index + 1),
            12.0,
            FontWeight::Regular,
            Color::rgba(1.0, 1.0, 1.0, 0.6),
        ));
    }

    Element::column(Role::Dialog)
        .with_test_id("lightbox-card")
        .with_label("Image preview")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .p(18.0)
                .gap(12.0)
                .align(Align::Center),
        )
        .child(toolbar(ctx, lightbox))
        .child(middle)
        .child(caption)
}

fn pill() -> Element {
    Element::row(Role::Region)
        .with_background(GLASS)
        .with_radius(999.0)
        .with_style(
            LayoutStyle::row()
                .gap(4.0)
                .padding(Edges::xy(8.0, 5.0))
                .shrink(0.0)
                .align(Align::Center),
        )
}

fn sep() -> Element {
    Element::container(Role::Separator)
        .with_style(
            LayoutStyle::default()
                .w(1.0)
                .h(16.0)
                .margin(Edges::xy(3.0, 0.0))
                .shrink(0.0),
        )
        .with_background(Color::rgba(1.0, 1.0, 1.0, 0.14))
}

struct Tool<'a> {
    id: &'a str,
    text: &'a str,
    name: &'a str,
    hint: &'a str,
    enabled: bool,
    pressed: bool,
}

fn tool(ctx: &RenderCtx<'_>, tool: Tool<'_>, action: UiAction) -> Element {
    let hovered = tool.enabled && ctx.is_hovered(tool.id);
    let focused = ctx.is_focused(tool.id);
    let bg = if tool.pressed {
        Color::rgba(1.0, 1.0, 1.0, 0.14)
    } else if hovered {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered { Color::WHITE } else { LIGHT_FG };
    let mut element = Element::row(Role::Button)
        .with_test_id(tool.id)
        .with_label(tool.name)
        .with_tooltip(tool.hint)
        .with_style(
            LayoutStyle::row()
                .min_w(30.0)
                .h(30.0)
                .px(9.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_radius(999.0)
        .with_action(action)
        .with_selected(tool.pressed)
        .with_disabled(!tool.enabled)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(if tool.enabled {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        })
        .child(label(tool.text, 12.0, FontWeight::Medium, fg));
    if focused {
        element = element.with_border(Border::new(1.0, ctx.tokens.focus_ring));
    }
    if tool.enabled {
        element
    } else {
        element.with_effects(0.35, 0.0, 0.0)
    }
}

fn toolbar(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let url = lightbox.current().url.clone();
    let mut tools = pill()
        .with_label("Image controls")
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-zoom-out",
                text: "−",
                name: "Zoom out",
                hint: "Zoom out (-)",
                enabled: lightbox.can_zoom_out(),
                pressed: false,
            },
            ShellAction::LightboxZoomBy(-LIGHTBOX_ZOOM_STEP).into(),
        ))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .min_w(44.0)
                        .shrink(0.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(
                    label(
                        format!("{}%", lightbox.percent()),
                        12.0,
                        FontWeight::Medium,
                        ZOOM_FG,
                    )
                    .with_test_id("lightbox-zoom")
                    .with_label(format!("Zoom {}%", lightbox.percent())),
                ),
        )
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-zoom-in",
                text: "+",
                name: "Zoom in",
                hint: "Zoom in (+)",
                enabled: lightbox.can_zoom_in(),
                pressed: false,
            },
            ShellAction::LightboxZoomBy(LIGHTBOX_ZOOM_STEP).into(),
        ));
    if lightbox.zoom() != 1.0 {
        tools = tools.child(tool(
            ctx,
            Tool {
                id: "lightbox-reset",
                text: "Reset",
                name: "Reset zoom",
                hint: "Reset zoom (0)",
                enabled: true,
                pressed: false,
            },
            ShellAction::LightboxFit.into(),
        ));
    }
    let actual = lightbox.is_actual_size();
    let (text, name, hint) = if actual {
        ("Fit", "Fit to window", "Fit to window (0)")
    } else {
        ("100%", "Show actual size (100%)", "Actual size, 100% (1)")
    };
    tools = tools
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-actual",
                text,
                name,
                hint,
                enabled: lightbox.knows_size(),
                pressed: actual,
            },
            ShellAction::LightboxActualSize.into(),
        ))
        .child(sep())
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-copy",
                text: "Copy",
                name: "Copy image",
                hint: "Copy image (⌘C)",
                enabled: true,
                pressed: false,
            },
            UiAction::Native(NativeAction::CopyImage { url: url.clone() }),
        ))
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-download",
                text: "Download",
                name: "Download image",
                hint: "Download image",
                enabled: true,
                pressed: false,
            },
            UiAction::Native(NativeAction::SaveAttachment {
                url,
                filename: Some(lightbox.current().original_name.clone()),
            }),
        ));

    let close_hovered = ctx.is_hovered("lightbox-close");
    let close_focused = ctx.is_focused("lightbox-close");
    let mut close_btn = Element::row(Role::Button)
        .with_test_id("lightbox-close")
        .with_label("Close image preview")
        .with_tooltip("Close (Esc)")
        .with_style(
            LayoutStyle::row()
                .w(36.0)
                .h(36.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(if close_hovered {
            Color::rgb(53.0 / 255.0, 53.0 / 255.0, 58.0 / 255.0)
        } else {
            Color::rgb(37.0 / 255.0, 37.0 / 255.0, 40.0 / 255.0)
        })
        .with_radius(18.0)
        .with_action(ShellAction::CloseLightbox.into())
        .with_focusable(true)
        .with_focused(close_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::X, Color::WHITE, 16.0));
    if close_focused {
        close_btn = close_btn.with_border(Border::new(1.0, ctx.tokens.focus_ring));
    }

    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).align(Align::Center))
        .child(spacer().with_style(LayoutStyle::row().w(36.0).shrink(0.0)))
        .child(spacer())
        .child(tools)
        .child(spacer())
        .child(close_btn)
}

fn step_button(ctx: &RenderCtx<'_>, id: &str, by: i32) -> Element {
    let (name, hint, icon) = if by < 0 {
        (
            "Previous image",
            "Previous image (Left arrow)",
            IconKind::ChevronLeft,
        )
    } else {
        (
            "Next image",
            "Next image (Right arrow)",
            IconKind::ChevronRight,
        )
    };
    let action = ShellAction::LightboxStep(by).into();
    icon_button(ctx, id, name, icon, 42.0, action).with_tooltip(hint)
}

fn stage(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let image = lightbox.current();
    let content = if lightbox.loaded().failed {
        pill().with_test_id("lightbox-failed").child(label(
            "Couldn’t load this image.",
            13.0,
            FontWeight::Regular,
            ZOOM_FG,
        ))
    } else {
        let shown = lightbox.shown(ctx.viewport);
        let (x, y) = lightbox.pan();
        let element = Element::image(image.url.clone(), shown, ObjectFit::Contain)
            .with_test_id(LIGHTBOX_IMAGE)
            .with_label(image.original_name.clone())
            .with_radius(14.0)
            .with_style(
                LayoutStyle::default()
                    .w(shown.width)
                    .h(shown.height)
                    .shrink(0.0),
            )
            .with_transform(Transform::new(x, y, 1.0));
        if lightbox.can_pan() {
            element.draggable("lightbox-pan")
        } else {
            element
        }
    };
    Element::column(Role::Region)
        .with_test_id("lightbox-stage")
        .zoom_on_wheel()
        .with_action(ShellAction::CloseLightbox.into())
        .with_focusable(false)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .h_full()
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .child(content)
}
