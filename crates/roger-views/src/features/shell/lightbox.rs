use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, Ease, Edges, FontWeight, IconKind, LayerKind, NativeAction, ObjectFit, Role,
    Shadow, ShellAction, Size, Transform, UiAction,
};
use roger_kit::{focus_ringed, label};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use roger_state::features::shell::{Lightbox, LIGHTBOX_IMAGE, LIGHTBOX_ZOOM_STEP};

const TOOLBAR_BG: Color = Color::rgba(30.0 / 255.0, 30.0 / 255.0, 34.0 / 255.0, 0.92);
const TOOL_INK: Color = Color::rgba(0xe4 as f32 / 255.0, 0xe4 as f32 / 255.0, 0xe7 as f32 / 255.0, 1.0);
const LABEL_INK: Color = Color::rgba(0xd4 as f32 / 255.0, 0xd4 as f32 / 255.0, 0xd8 as f32 / 255.0, 1.0);
const COUNTER_INK: Color = Color::rgba(0xa1 as f32 / 255.0, 0xa1 as f32 / 255.0, 0xaa as f32 / 255.0, 1.0);
const CLOSE_BG: Color = Color::rgba(0x25 as f32 / 255.0, 0x25 as f32 / 255.0, 0x28 as f32 / 255.0, 1.0);
const CLOSE_HOVER: Color = Color::rgba(0x35 as f32 / 255.0, 0x35 as f32 / 255.0, 0x3a as f32 / 255.0, 1.0);
const NAV_BG: Color = Color::rgba(32.0 / 255.0, 32.0 / 255.0, 36.0 / 255.0, 0.88);
const NAV_HOVER: Color = Color::rgba(52.0 / 255.0, 52.0 / 255.0, 58.0 / 255.0, 0.96);

// why: not `modal`, because the picture takes the whole window.
pub fn lightbox(ctx: &RenderCtx<'_>) -> Option<Element> {
    let lightbox = ctx.state.features.shell.lightbox.as_ref();
    let key = "modal:lightbox";
    let raw = ctx.ui.motion.value(key, 0.0);
    let open = lightbox.is_some();
    if !open && raw <= 0.0 {
        return None;
    }
    let (opacity, target, ms, ease) = if open {
        (raw.clamp(0.0, 1.0), 1.0, 180, Ease::Out)
    } else {
        let p = (1.0 - raw).clamp(0.0, 1.0);
        (1.0 - p * p, 0.0, 100, Ease::Linear)
    };
    let close = open.then(|| UiAction::from(ShellAction::CloseLightbox));
    let layer = LayerSpec {
        kind: LayerKind::Modal,
        anchor: None,
        placement: Placement::default(),
        dismiss: close.clone(),
        takes_focus: open,
        autofocus: None,
        inert: !open,
    };
    let mut backdrop = Element::column(Role::Region)
        .with_test_id("lightbox")
        .with_focusable(false)
        .with_background(Color::rgba(0.0, 0.0, 0.0, 0.86))
        .with_style(
            LayoutStyle::column()
                .w(ctx.viewport.width)
                .h(ctx.viewport.height)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_layer(layer)
        .with_motion(key, 0.0, target, ms, ease)
        .with_effects(opacity, 0.0, 0.0);
    backdrop.action = close;
    if let Some(lightbox) = lightbox {
        backdrop = backdrop.child(card(ctx, lightbox));
    }
    Some(backdrop)
}

fn card(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let (index, count) = lightbox.position();

    let mut caption = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .min_w(0.0)
                .max_w_full()
                .gap(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(
                lightbox.current().original_name.clone(),
                13.0,
                FontWeight::Regular,
                LABEL_INK,
            )
            .ellipsis(),
        );
    if count > 1 {
        caption = caption.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(8.0, 2.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(Color::rgba(1.0, 1.0, 1.0, 0.08))
                .with_radius(999.0)
                .child(label(
                    format!("{} / {count}", index + 1),
                    12.0,
                    FontWeight::Regular,
                    COUNTER_INK,
                )),
        );
    }

    let content = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .min_w(0.0)
                .max_w(ctx.viewport.width * 0.86)
                .max_h(ctx.viewport.height * 0.86)
                .gap(12.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(stage(ctx, lightbox))
        .child(caption);

    let mut dialog = Element::column(Role::Dialog)
        .with_test_id("lightbox-card")
        .with_label("Image preview")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(content)
        .child(toolbar(ctx, lightbox))
        .child(close_button(ctx));

    if count > 1 {
        let mid_y = ((ctx.viewport.height - 42.0) * 0.5).max(0.0);
        dialog = dialog
            .child(
                step_button(ctx, "lightbox-previous", -1).with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset {
                            top: Some(mid_y),
                            left: Some(20.0),
                            right: None,
                            bottom: None,
                        })
                        .w(42.0)
                        .h(42.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                ),
            )
            .child(
                step_button(ctx, "lightbox-next", 1).with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset {
                            top: Some(mid_y),
                            left: None,
                            right: Some(20.0),
                            bottom: None,
                        })
                        .w(42.0)
                        .h(42.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                ),
            );
    }

    dialog
}

fn pill() -> Element {
    Element::row(Role::Region)
        .with_background(TOOLBAR_BG)
        .with_radius(999.0)
        .with_style(
            LayoutStyle::row()
                .gap(4.0)
                .padding(Edges::xy(8.0, 5.0))
                .shrink(0.0)
                .align(Align::Center),
        )
}

fn bar_divider() -> Element {
    Element::container(Role::Region)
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
    icon: IconKind,
    icon_size: f32,
    text: Option<&'a str>,
    name: &'a str,
    hint: &'a str,
    enabled: bool,
    pressed: bool,
}

fn tool(ctx: &RenderCtx<'_>, tool: Tool<'_>, action: UiAction) -> Element {
    let hovered = tool.enabled && ctx.is_hovered(tool.id);
    let bg = if tool.pressed {
        Color::rgba(1.0, 1.0, 1.0, 0.14)
    } else if hovered {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::TRANSPARENT
    };
    let fg = if hovered { Color::WHITE } else { TOOL_INK };
    let style = if tool.text.is_some() {
        LayoutStyle::row()
            .min_w(30.0)
            .h(30.0)
            .px(9.0)
            .gap(5.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .shrink(0.0)
    } else {
        LayoutStyle::row()
            .w(30.0)
            .h(30.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .shrink(0.0)
    };
    let mut element = Element::row(Role::Button)
        .with_test_id(tool.id)
        .with_label(tool.name)
        .with_selected(tool.pressed)
        .with_tooltip(tool.hint)
        .with_action(action)
        .with_focusable(tool.enabled)
        .with_disabled(!tool.enabled)
        .with_cursor(if tool.enabled {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        })
        .with_background(bg)
        .with_radius(999.0)
        .with_style(style)
        .child(Element::icon(tool.icon, fg, tool.icon_size));
    if let Some(text) = tool.text {
        element = element.child(label(text, 12.0, FontWeight::Medium, fg));
    }
    if !tool.enabled {
        element = element.with_effects(0.35, 0.0, 0.0);
    }
    element
}

fn toolbar(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let url = lightbox.current().url.clone();
    let mut tools = pill()
        .with_label("Image controls")
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-zoom-out",
                icon: IconKind::ZoomOut,
                icon_size: 16.0,
                text: None,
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
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .child(
                    label(
                        format!("{}%", lightbox.percent()),
                        12.0,
                        FontWeight::Medium,
                        LABEL_INK,
                    )
                    .with_test_id("lightbox-zoom")
                    .with_label(format!("Zoom {}%", lightbox.percent())),
                ),
        )
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-zoom-in",
                icon: IconKind::ZoomIn,
                icon_size: 16.0,
                text: None,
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
                icon: IconKind::RotateCcw,
                icon_size: 15.0,
                text: None,
                name: "Reset zoom",
                hint: "Reset zoom (0)",
                enabled: true,
                pressed: false,
            },
            ShellAction::LightboxFit.into(),
        ));
    }
    let actual = lightbox.is_actual_size();
    let (icon, text, name, hint) = if actual {
        (
            IconKind::Maximize,
            "Fit",
            "Fit to window",
            "Fit to window (0)",
        )
    } else {
        (
            IconKind::Scan,
            "100%",
            "Show actual size (100%)",
            "Actual size, 100% (1)",
        )
    };
    tools = tools
        .child(bar_divider())
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-actual",
                icon,
                icon_size: 15.0,
                text: Some(text),
                name,
                hint,
                enabled: lightbox.knows_size(),
                pressed: actual,
            },
            ShellAction::LightboxActualSize.into(),
        ))
        .child(bar_divider())
        .child(tool(
            ctx,
            Tool {
                id: "lightbox-copy",
                icon: IconKind::Copy,
                icon_size: 15.0,
                text: None,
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
                icon: IconKind::Download,
                icon_size: 16.0,
                text: None,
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

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset {
                    top: Some(18.0),
                    left: Some(0.0),
                    right: Some(0.0),
                    bottom: None,
                })
                .justify(Justify::Center)
                .align(Align::Center),
        )
        .child(tools)
}

fn close_button(ctx: &RenderCtx<'_>) -> Element {
    let close_id = "lightbox-close";
    let close_btn = Element::row(Role::Button)
        .with_test_id(close_id)
        .with_label("Close image preview")
        .with_tooltip("Close (Esc)")
        .with_action(ShellAction::CloseLightbox.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(if ctx.is_hovered(close_id) {
            CLOSE_HOVER
        } else {
            CLOSE_BG
        })
        .with_radius(18.0)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset {
                    top: Some(18.0),
                    left: None,
                    right: Some(18.0),
                    bottom: None,
                })
                .w(36.0)
                .h(36.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::X, Color::WHITE, 18.0));
    focus_ringed(close_btn, ctx.is_focused(close_id), ctx.tokens)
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
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_tooltip(hint)
        .with_action(ShellAction::LightboxStep(by).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(if ctx.is_hovered(id) {
            NAV_HOVER
        } else {
            NAV_BG
        })
        .with_radius(21.0)
        .with_style(
            LayoutStyle::row()
                .w(42.0)
                .h(42.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(icon, Color::WHITE, 22.0))
}

fn stage(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let image = lightbox.current();
    let max_w = (ctx.viewport.width * 0.84).max(1.0);
    let max_h = (ctx.viewport.height * 0.76).max(1.0);
    let content = if lightbox.loaded().failed {
        pill().with_test_id("lightbox-failed").child(label(
            "Couldn’t load this image.",
            13.0,
            FontWeight::Regular,
            LABEL_INK,
        ))
    } else if lightbox.knows_size() {
        let shown = lightbox.shown(ctx.viewport);
        let (x, y) = lightbox.pan();
        let element = Element::image(image.url.clone(), shown, ObjectFit::Contain)
            .with_test_id(LIGHTBOX_IMAGE)
            .with_label(image.original_name.clone())
            .with_radius(14.0)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 20.0,
                blur: 60.0,
                spread: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.6),
            })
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
    } else {
        Element::image(image.url.clone(), Size::new(1.0, 1.0), ObjectFit::Contain)
            .with_test_id(LIGHTBOX_IMAGE)
            .with_label(image.original_name.clone())
            .with_radius(14.0)
            .with_style(LayoutStyle::default().w(1.0).h(1.0).shrink(0.0))
    };
    let mut style = LayoutStyle::column()
        .max_w(max_w)
        .max_h(max_h)
        .align(Align::Center)
        .justify(Justify::Center)
        .clip();
    if !lightbox.knows_size() {
        style = style.min_w(120.0).min_h(120.0);
    }
    Element::column(Role::Region)
        .with_test_id("lightbox-stage")
        .with_tooltip(if lightbox.can_pan() {
            "Drag to pan · ⌘+scroll to zoom"
        } else {
            "⌘+scroll to zoom"
        })
        .zoom_on_wheel()
        .with_focusable(false)
        .with_style(style)
        .child(content)
}
