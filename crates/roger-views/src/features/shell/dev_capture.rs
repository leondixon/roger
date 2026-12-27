use crate::main_view::RenderCtx;
use roger_core::{
    Border, CaptureState, Color, CursorKind, FontKind, FontWeight, IconKind, NativeAction, Role,
    Shadow, TextAlign, TextStyle, ThemeMode, UiAction, ViewMode,
};
use roger_kit::label;
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayerSpec, LayoutStyle};

const SCREENSHOT_ID: &str = "dev-capture-screenshot";
const RECORD_ID: &str = "dev-capture-record";

pub fn dev_capture_pill(ctx: &RenderCtx<'_>) -> Option<Element> {
    if !ctx.state.is_dev_mode() || ctx.state.view_mode == ViewMode::QuickEntry {
        return None;
    }

    let tokens = ctx.tokens;
    let capture = &ctx.state.native.capture;
    let encoding = capture.state == CaptureState::Encoding;
    let recording = capture.state == CaptureState::Recording;

    let (top, right) = if ctx.state.inspector_open() {
        (52.0, 16.0)
    } else {
        (8.0, 12.0)
    };

    let border_color = if recording {
        tokens.danger
    } else {
        tokens.border_medium
    };

    let screenshot_hovered = !encoding && ctx.is_hovered(SCREENSHOT_ID);
    let screenshot_pressed = !encoding && ctx.is_pressed(SCREENSHOT_ID);
    let screenshot_bg = if screenshot_pressed {
        tokens.bg_surface_active
    } else if screenshot_hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let screenshot_fg = if encoding {
        tokens.text_muted
    } else if screenshot_hovered || screenshot_pressed {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };

    let mut screenshot_btn = Element::row(Role::Button)
        .with_test_id(SCREENSHOT_ID)
        .with_label("Screenshot")
        .with_tooltip("Copy window screenshot to clipboard")
        .with_action(UiAction::Native(NativeAction::CaptureScreenshot))
        .with_focusable(true)
        .with_disabled(encoding)
        .with_cursor(if encoding {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(7.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(screenshot_bg)
        .with_radius(999.0)
        .child(Element::icon(IconKind::Camera, screenshot_fg, 12.5));

    if !encoding && ctx.is_focused(SCREENSHOT_ID) {
        screenshot_btn = screenshot_btn.with_border(Border::new(1.0, tokens.focus_ring));
    }

    let divider = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w(1.0).h(12.0).shrink(0.0))
        .with_background(tokens.border_subtle);

    let record_btn = build_record_button(ctx, capture.state, capture.started_at_ms);

    let pill = Element::row(Role::Region)
        .with_test_id("dev-capture-pill")
        .with_label("Dev capture controls")
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::tr(top, right))
                .h(28.0)
                .px(4.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, border_color))
        .with_radius(999.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 2.0,
            blur: 8.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.22),
        })
        .child(screenshot_btn)
        .child(divider)
        .child(record_btn);

    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(ctx.viewport.width)
                    .h(ctx.viewport.height),
            )
            .with_layer(LayerSpec::overlay())
            .child(pill),
    )
}

fn build_record_button(
    ctx: &RenderCtx<'_>,
    state: CaptureState,
    started_at_ms: Option<u64>,
) -> Element {
    let tokens = ctx.tokens;
    let encoding = state == CaptureState::Encoding;
    let hovered = !encoding && ctx.is_hovered(RECORD_ID);
    let pressed = !encoding && ctx.is_pressed(RECORD_ID);

    let (btn_label, tooltip, bg, icon, text_el) = match state {
        CaptureState::Idle => {
            let bg = if pressed {
                tokens.bg_surface_active
            } else if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            };
            let fg = if hovered || pressed {
                tokens.text_primary
            } else {
                tokens.text_secondary
            };
            (
                "Record".to_string(),
                "Record window to clipboard",
                bg,
                Element::icon(IconKind::Dot, tokens.danger, 10.0),
                label("Rec", tokens.size_2xs, FontWeight::Medium, fg),
            )
        }
        CaptureState::Recording => {
            let secs = started_at_ms
                .map(|start| (ctx.state.now_ms.max(0) as u64).saturating_sub(start) / 1000)
                .unwrap_or(0);
            let elapsed = format!("{}:{:02}", secs / 60, secs % 60);
            let alpha = match (tokens.theme, pressed, hovered) {
                (ThemeMode::Dark, true, _) => 0.26,
                (ThemeMode::Dark, false, true) => 0.22,
                (ThemeMode::Dark, false, false) => 0.16,
                (ThemeMode::Light, true, _) => 0.18,
                (ThemeMode::Light, false, true) => 0.14,
                (ThemeMode::Light, false, false) => 0.10,
            };
            (
                format!("Stop recording ({elapsed})"),
                "Stop recording and copy video to clipboard",
                tokens.danger.with_alpha(alpha),
                Element::icon(IconKind::Stop, tokens.danger, 10.0),
                Element::text(
                    elapsed,
                    TextStyle {
                        font: FontKind::Mono,
                        size: tokens.size_2xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.0,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ),
            )
        }
        CaptureState::Encoding => (
            "Saving recording".to_string(),
            "Encoding recording to clipboard",
            Color::TRANSPARENT,
            Element::icon(IconKind::Loader2, tokens.text_secondary, 11.5),
            label(
                "Saving…",
                tokens.size_2xs,
                FontWeight::Medium,
                tokens.text_secondary,
            ),
        ),
    };

    let mut btn = Element::row(Role::Button)
        .with_test_id(RECORD_ID)
        .with_label(btn_label)
        .with_tooltip(tooltip)
        .with_action(UiAction::Native(NativeAction::ToggleScreenRecording))
        .with_focusable(true)
        .with_disabled(encoding)
        .with_cursor(if encoding {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(7.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(999.0)
        .child(icon)
        .child(text_el);

    if !encoding && ctx.is_focused(RECORD_ID) {
        btn = btn.with_border(Border::new(1.0, tokens.focus_ring));
    }

    btn
}
