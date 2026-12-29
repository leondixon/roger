use crate::main_view::RenderCtx;
use roger_core::{
    derive_dev_backend_update_display, Border, CursorKind, DevBackendState,
    DevBackendUpdateDisplay, Ease, Edges, FontKind, FontWeight, IconKind, PixelSpriteKind,
    ResolvedTokens, Role, SettingsSection, SetupStep, TextAlign, TextStyle, UiAction,
};
use roger_kit::label;
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_state::logic::threads::threads_hud::compute_threads_dock_layout;

const MAX_DEV_ERROR_CHARS: usize = 90;

pub(crate) fn build_titlebar(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let brand_icon = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .p(1.0)
                .margin(Edges::all(-1.0))
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(6.0)
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 20.0));

    let mut brand = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(7.0).shrink(0.0))
        .child(brand_icon);
    if ctx.viewport.width > 680.0 {
        brand = brand.child(
            Element::text(
                "Roger",
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.5,
                    weight: FontWeight::Bold,
                    line_height: 1.45,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(-0.02),
        );
    }

    let dev_controls = (!ctx.state.inspector_open())
        .then(|| super::dev_capture_pill(ctx))
        .flatten();
    let mut bar = Element::row(Role::Region)
        .with_test_id("titlebar")
        .with_label("Titlebar")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 88.0))
                .align(Align::Center)
                .justify(Justify::Start)
                .gap(7.0)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(brand);
    if let Some(controls) = dev_controls {
        bar = bar.child(roger_kit::spacer()).child(controls);
    }
    bar
}

pub(crate) fn bottom_left_lifted(ctx: &RenderCtx<'_>) -> bool {
    let stage_w = (ctx.viewport.width - 12.0).max(320.0);
    if compute_threads_dock_layout(stage_w).lift_pill_above_launcher {
        return true;
    }
    let has_update_pill = ctx.state.app_update_pill().is_some()
        || ctx.state.agent_update_pill().is_some()
        || ctx.state.behind_origin_pill().is_some()
        || derive_dev_backend_update_display(Some(&ctx.state.dev_backend_status)).is_some();
    stage_w < 1390.0 && has_update_pill
}

pub(crate) fn build_bottom_left_controls(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;

    let settings_btn = frameless_icon_text_btn(
        "open-settings-btn",
        "Settings",
        IconKind::Settings,
        UiAction::OpenSettings(SettingsSection::General),
        ctx.is_hovered("open-settings-btn"),
        ctx.is_pressed("open-settings-btn"),
        tokens,
    )
    .with_tooltip("Settings (⌘,)");

    let models_btn = frameless_icon_text_btn(
        "open-models-btn",
        "Models",
        IconKind::Cpu,
        UiAction::OpenSetup(SetupStep::Models),
        ctx.is_hovered("open-models-btn"),
        ctx.is_pressed("open-models-btn"),
        tokens,
    )
    .with_tooltip("Choose models");

    let target_bottom = if bottom_left_lifted(ctx) { 86.0 } else { 16.0 };
    let bottom = ctx.ui.motion.value("bottom-left:bottom", target_bottom);

    let mut row = Element::row(Role::Region)
        .with_test_id("bottom-left-controls")
        .with_label("Bottom left controls")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(bottom, 16.0))
                .max_w((ctx.viewport.width - 32.0).max(0.0))
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .gap(6.0),
        )
        .with_motion("bottom-left:bottom", target_bottom, target_bottom, 180, Ease::Out)
        .child(settings_btn)
        .child(models_btn)
        .children(super::update_pills(ctx));

    if let Some(dev_update) =
        derive_dev_backend_update_display(Some(&ctx.state.dev_backend_status))
    {
        row = row.child(build_dev_backend_pill(ctx, &dev_update, tokens));
    }

    row
}

fn build_dev_backend_pill(
    ctx: &RenderCtx<'_>,
    display: &DevBackendUpdateDisplay,
    tokens: &ResolvedTokens,
) -> Element {
    let hovered = ctx.is_hovered("dev-backend-pill");
    let focused = ctx.is_focused("dev-backend-pill");
    let target_opacity =
        if hovered || focused || display.busy || display.is_error || display.is_waiting {
            1.0
        } else {
            0.78
        };
    let opacity = ctx
        .ui
        .motion
        .value("dev-backend-pill:opacity", target_opacity);
    let disabled = display.state == DevBackendState::Reloading;
    let click_action = match display.state {
        DevBackendState::Reloading => None,
        DevBackendState::Building | DevBackendState::Clean => Some(UiAction::ToggleDevAutoSync),
        DevBackendState::Error | DevBackendState::WaitingSafePoint | DevBackendState::Stale => {
            Some(UiAction::ReloadDevBackend)
        }
    };
    let (bg, border_color, lead_icon, lead_color, tail_icon, tail_color) = if display.is_error {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            tokens.danger,
            IconKind::AlertTriangle,
            tokens.danger,
            Some(IconKind::ArrowUpCircle),
            tokens.accent_text,
        )
    } else if display.is_paused {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            tokens.border_subtle,
            IconKind::Pause,
            tokens.text_muted,
            None,
            tokens.text_muted,
        )
    } else if display.is_waiting {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if hovered {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::ArrowUpCircle),
            tokens.accent_text,
        )
    } else if display.state == DevBackendState::Building {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if hovered {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::Loader2),
            tokens.accent_text,
        )
    } else if display.state == DevBackendState::Reloading {
        (
            tokens.bg_surface,
            tokens.border_medium,
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::Loader2),
            tokens.accent_text,
        )
    } else {
        (
            if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if hovered {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
            IconKind::Refresh,
            tokens.text_secondary,
            Some(IconKind::ArrowUpCircle),
            tokens.accent_text,
        )
    };
    let label_color = if display.is_paused {
        tokens.text_secondary
    } else {
        tokens.text_primary
    };

    let mut pill = Element::row(Role::Button)
        .with_test_id("dev-backend-pill")
        .with_label(&display.aria_label)
        .with_tooltip(&display.tooltip)
        .with_disabled(disabled)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(11.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_motion(
            "dev-backend-pill:opacity",
            target_opacity,
            target_opacity,
            100,
            Ease::Out,
        )
        .with_effects(opacity, 0.0, 0.0)
        .child(Element::icon(lead_icon, lead_color, 13.0))
        .child(
            label(&display.label, 11.5, FontWeight::Medium, label_color)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );

    if let Some(error) = &display.error {
        // why: beside the other buttons, a pill this long would cover the composer.
        pill.style = pill
            .style
            .pos_absolute(AbsoluteInset::bl(72.0, 0.0))
            .max_w((ctx.viewport.width - 32.0).max(160.0))
            .min_w(0.0);
        pill = pill.child(
            label(
                truncate_chars(error, MAX_DEV_ERROR_CHARS),
                11.5,
                FontWeight::Regular,
                tokens.text_secondary,
            )
            .ellipsis(),
        );
    }

    if let Some(tail) = tail_icon {
        pill = pill.child(Element::icon(tail, tail_color, 13.0));
    }

    if let Some(action) = click_action {
        pill = pill
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer);
    }

    pill
}

fn frameless_icon_text_btn(
    test_id: &str,
    text: &str,
    icon: IconKind,
    action: UiAction,
    hovered: bool,
    pressed: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fg = if pressed || hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(9.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 14.0))
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if pressed {
        el = el.with_background(tokens.bg_selected);
    } else if hovered {
        el = el.with_background(tokens.sidebar_row_hover);
    }
    el
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}
