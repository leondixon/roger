use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, FontKind, FontWeight, InspectorAction, ObjectFit, Role, Size, TextAlign,
    TextStyle,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::OrchArtifact;
use roger_state::logic::threads::design_canvas::artifact_kind_label;
use roger_state::logic::threads::thumbnails::{artifact_thumbnail_source, visual_card_thumbnails};

const THUMB_NATURAL: Size = Size::new(320.0, 200.0);
const REVIEW_THUMB_W: f32 = 128.0;
const REVIEW_THUMB_H: f32 = 80.0;
const MAX_REVIEW_THUMBS: usize = 3;

pub(crate) fn result_picture(
    ctx: &RenderCtx<'_>,
    sub_id: &str,
    artifact: Option<&OrchArtifact>,
    picture_h: f32,
) -> Element {
    let tokens = ctx.tokens;
    let shown = artifact.map_or_else(
        || "No result".to_string(),
        |artifact| artifact.title.clone(),
    );
    let source = artifact.and_then(artifact_thumbnail_source);
    let show_fallback = source
        .as_deref()
        .is_none_or(|src| !src.starts_with("data:"));
    let mut picture = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h(picture_h)
                .px(12.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .with_radii(roger_core::CornerRadii {
            tl: 7.0,
            tr: 7.0,
            br: 0.0,
            bl: 0.0,
        });
    if show_fallback {
        picture = picture.child(Element::text(
            shown.clone(),
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_muted,
                align: TextAlign::Center,
                wrap: true,
            },
        ));
    }
    if let Some(source) = source {
        picture = picture.child(
            Element::image(source, THUMB_NATURAL, ObjectFit::Cover)
                .with_test_id(format!("results-thumb-{sub_id}"))
                .with_label(shown)
                .with_style(
                    LayoutStyle::default()
                        .w_full()
                        .h(picture_h)
                        .pos_absolute(AbsoluteInset::fill()),
                ),
        );
    }
    picture
}

pub(crate) fn review_thumbnail_strip(
    ctx: &RenderCtx<'_>,
    artifacts: &[&OrchArtifact],
) -> Option<Element> {
    let thumbs = visual_card_thumbnails(artifacts, MAX_REVIEW_THUMBS);
    if thumbs.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let mut strip = Element::row(Role::Region)
        .with_test_id("review-thumbnails")
        .with_label("Visual previews")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        );
    for (artifact, source) in thumbs {
        let id = format!("review-thumb-{}", artifact.id);
        let hovered = ctx.is_hovered(&id);
        let focused = ctx.is_focused(&id);
        let border = if focused {
            tokens.focus_ring
        } else if hovered {
            tokens.border_medium
        } else {
            tokens.border_subtle
        };
        let kind = artifact_kind_label(&artifact.kind).to_lowercase();
        let show_fallback = !source.starts_with("data:");
        let mut tile = Element::column(Role::Button)
            .with_test_id(&id)
            .with_label(artifact.title.clone())
            .with_tooltip(format!("Open {kind} full-screen: {}", artifact.title))
            .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::column()
                    .w(REVIEW_THUMB_W)
                    .h(REVIEW_THUMB_H)
                    .px(8.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0)
                    .clip(),
            )
            .with_background(tokens.bg_chat)
            .with_border(Border::new(1.0, border))
            .with_radius(6.0);
        if show_fallback {
            tile = tile.child(Element::text(
                artifact.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 10.5,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Center,
                    wrap: true,
                },
            ));
        }
        tile = tile.child(
            Element::image(source, THUMB_NATURAL, ObjectFit::Cover)
                .with_radius(5.0)
                .with_style(
                    LayoutStyle::default()
                        .w(REVIEW_THUMB_W - 2.0)
                        .h(REVIEW_THUMB_H - 2.0)
                        .pos_absolute(AbsoluteInset::new(
                            Some(1.0),
                            Some(1.0),
                            Some(1.0),
                            Some(1.0),
                        )),
                ),
        );
        strip = strip.child(tile);
    }
    Some(strip)
}
