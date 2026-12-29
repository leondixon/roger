mod api_keys;
mod chrome;
pub(crate) mod compact;
mod connection;
mod dev_capture;
mod lightbox;
pub(crate) mod new_thread;
mod project_modal;
mod search;
mod toasts;
mod trust_banner;
mod update_pills;

pub use api_keys::api_key_modal;
pub(crate) use chrome::{bottom_left_lifted, build_bottom_left_controls, build_titlebar};
pub use connection::first_load;
pub use dev_capture::dev_capture_pill;
pub use lightbox::lightbox;
pub use project_modal::project_modal;
pub use search::search_palette;
pub use toasts::notification_overlay;
pub use update_pills::update_pills;

use crate::main_view::RenderCtx;
use roger_core::{Color, Ease, Edges, LayerKind, Role, Transform, UiAction};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement};

pub(crate) struct DialogSpec {
    pub id: &'static str,
    pub open: bool,
    pub dismiss: Option<UiAction>,
    pub autofocus: Option<String>,
    pub top_anchored: bool,
}

pub(crate) fn dialog_modal(
    ctx: &RenderCtx<'_>,
    spec: DialogSpec,
    card: impl FnOnce() -> Element,
) -> Option<Element> {
    let key = format!("modal:{}", spec.id);
    let raw = ctx.ui.motion.value(&key, 0.0);
    if !spec.open && raw <= 0.0 {
        return None;
    }
    let (opacity, scale, target, ms, ease) = if spec.open {
        let t = raw.clamp(0.0, 1.0);
        (t, 0.95 + 0.05 * t, 1.0, 180, Ease::Out)
    } else {
        let p = (1.0 - raw).clamp(0.0, 1.0);
        let eased = p * p;
        (1.0 - eased, 1.0 - 0.03 * eased, 0.0, 100, Ease::Linear)
    };
    let dismiss = spec.dismiss.filter(|_| spec.open);
    let mut card = card();
    card.test_id
        .get_or_insert_with(|| format!("{}-card", spec.id));
    let top = (ctx.viewport.height * 0.18).round();
    let stage_style = if ctx.is_compact() {
        LayoutStyle::column().w_full().h_full()
    } else if spec.top_anchored {
        LayoutStyle::column()
            .w_full()
            .h_full()
            .align(Align::Center)
            .justify(Justify::Start)
            .padding(Edges::new(top, 24.0, 24.0, 24.0))
    } else {
        LayoutStyle::column()
            .w_full()
            .h_full()
            .align(Align::Center)
            .justify(Justify::Center)
            .p(24.0)
    };
    let mut stage = Element::column(Role::Region)
        .with_style(stage_style)
        .child(card);
    if scale < 0.9999 {
        let cx = ctx.viewport.width * 0.5;
        let cy = if spec.top_anchored {
            (top + 220.0).min(ctx.viewport.height * 0.5)
        } else {
            ctx.viewport.height * 0.5
        };
        stage = stage.with_transform(Transform::new(
            cx * (1.0 - scale),
            cy * (1.0 - scale),
            scale,
        ));
    }
    let mut backdrop = Element::column(Role::Region);
    backdrop.action = dismiss.clone();
    Some(
        backdrop
            .with_test_id(spec.id)
            .with_style(
                LayoutStyle::column()
                    .w(ctx.viewport.width)
                    .h(ctx.viewport.height),
            )
            .with_background(Color::rgba(0.0, 0.0, 0.0, 0.50))
            .with_layer(LayerSpec {
                kind: LayerKind::Modal,
                anchor: None,
                placement: Placement::default(),
                dismiss,
                takes_focus: spec.open,
                autofocus: spec.autofocus,
                inert: !spec.open,
            })
            .with_motion(key, 0.0, target, ms, ease)
            .with_effects(opacity, 0.0, 0.0)
            .child(stage),
    )
}
