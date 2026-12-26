use super::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    FontWeight, IconKind, LayerKind, NativeAction, ObjectFit, Role, ShellAction, Transform,
    UiAction,
};
use roger_kit::{button, label, spacer, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};
use roger_state::features::shell::{Lightbox, LIGHTBOX_IMAGE, LIGHTBOX_ZOOM_STEP};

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
        .with_background(ctx.tokens.shadow_modal.with_alpha(0.9))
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

    let mut caption = pill(ctx).child(label(
        lightbox.current().original_name.clone(),
        13.0,
        FontWeight::Regular,
        ctx.tokens.text_secondary,
    ));
    if count > 1 {
        caption = caption.child(label(
            format!("{} / {count}", index + 1),
            12.0,
            FontWeight::Regular,
            ctx.tokens.text_muted,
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

fn pill(ctx: &RenderCtx<'_>) -> Element {
    Element::row(Role::Region)
        .with_background(ctx.tokens.bg_surface)
        .with_radius(20.0)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .p(6.0)
                .shrink(0.0)
                .align(Align::Center),
        )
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
    let variant = if tool.pressed {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Ghost
    };
    let element = button(
        tool.id,
        tool.text,
        variant,
        None,
        action,
        tool.enabled && ctx.is_hovered(tool.id),
        ctx.is_focused(tool.id),
        ctx.tokens,
    )
    .with_label(tool.name)
    .with_selected(tool.pressed)
    .with_tooltip(tool.hint)
    .with_disabled(!tool.enabled);
    if tool.enabled {
        element
    } else {
        element.with_effects(0.4, 0.0, 0.0)
    }
}

fn toolbar(ctx: &RenderCtx<'_>, lightbox: &Lightbox) -> Element {
    let url = lightbox.current().url.clone();
    let mut tools = pill(ctx)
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
            label(
                format!("{}%", lightbox.percent()),
                12.0,
                FontWeight::Medium,
                ctx.tokens.text_primary,
            )
            .with_test_id("lightbox-zoom")
            .with_label(format!("Zoom {}%", lightbox.percent())),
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

    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).align(Align::Center))
        .child(spacer().with_style(LayoutStyle::row().w(36.0).shrink(0.0)))
        .child(spacer())
        .child(tools)
        .child(spacer())
        .child(
            icon_button(
                ctx,
                "lightbox-close",
                "Close image preview",
                IconKind::X,
                36.0,
                ShellAction::CloseLightbox.into(),
            )
            .with_tooltip("Close (Esc)"),
        )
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
        pill(ctx).with_test_id("lightbox-failed").child(label(
            "Couldn’t load this image.",
            13.0,
            FontWeight::Regular,
            ctx.tokens.text_secondary,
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
