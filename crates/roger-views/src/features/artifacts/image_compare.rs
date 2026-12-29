use crate::features::widgets::{empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    encode_image_diff_source, ArtifactsAction, Border, Color, CursorKind, Edges, FontKind,
    FontWeight, IconKind, ImageCompareAction, ImageCompareMode, ObjectFit, Role, Size, TextAlign,
    TextStyle, UiAction,
};
use roger_kit::{label, split_wrapping_row, wrapping_row, ButtonVariant};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{artifact_media_path, OrchArtifact};
use roger_state::features::artifacts::image_compare::{ImageCompareState, IMAGE_COMPARE_SLIDER};

const NATURAL: Size = Size::new(1280.0, 800.0);

fn action(act: ImageCompareAction) -> UiAction {
    ArtifactsAction::ImageCompare(act).into()
}

pub fn image_source(artifact: &OrchArtifact) -> Option<String> {
    let inline = artifact
        .content
        .as_deref()
        .map(str::trim)
        .filter(|c| c.starts_with("data:"));
    match (inline, &artifact.path) {
        (Some(data), _) => Some(data.to_string()),
        (None, Some(_)) => Some(artifact_media_path(&artifact.id)),
        (None, None) => None,
    }
}

pub fn version_pair<'a>(
    versions: &[&'a OrchArtifact],
    active: &'a OrchArtifact,
) -> Option<(&'a OrchArtifact, &'a OrchArtifact, usize, usize)> {
    if versions.len() < 2 {
        return None;
    }
    let idx = versions.iter().position(|v| v.id == active.id)?;
    if idx > 0 {
        Some((versions[idx - 1], versions[idx], idx, idx + 1))
    } else {
        Some((versions[0], versions[1], 1, 2))
    }
}

pub fn active_compare<'a>(
    ctx: &'a RenderCtx<'_>,
    versions: &[&'a OrchArtifact],
) -> Option<(&'a OrchArtifact, &'a OrchArtifact, usize, usize, &'a ImageCompareState)> {
    let state = ctx.state.features.artifacts.image_compare.as_ref()?;
    let before_idx = versions.iter().position(|v| v.id == state.before_id)?;
    let after_idx = versions.iter().position(|v| v.id == state.after_id)?;
    Some((
        versions[before_idx],
        versions[after_idx],
        before_idx + 1,
        after_idx + 1,
        state,
    ))
}

pub fn trigger_button(
    ctx: &RenderCtx<'_>,
    versions: &[&OrchArtifact],
    active: &OrchArtifact,
) -> Option<Element> {
    if active.kind != "image" {
        return None;
    }
    let (before, after, v_before, v_after) = version_pair(versions, active)?;
    let comparing = ctx
        .state
        .features
        .artifacts
        .image_compare
        .as_ref()
        .is_some_and(|s| s.matches_pair(&before.id, &after.id));
    let text = if comparing {
        format!("Comparing v{v_before} → v{v_after}")
    } else {
        format!("Compare v{v_before} → v{v_after}")
    };
    Some(
        small_button(
            ctx,
            "image-compare-toggle",
            text,
            if comparing {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            },
            Some(IconKind::GitCompare),
            action(ImageCompareAction::Toggle {
                before_id: before.id.clone(),
                after_id: after.id.clone(),
            }),
        )
        .with_selected(comparing)
        .with_tooltip(format!(
            "Compare v{v_before} and v{v_after} side by side, slider, or difference"
        )),
    )
}

pub fn build(
    ctx: &RenderCtx<'_>,
    before: &OrchArtifact,
    after: &OrchArtifact,
    v_before: usize,
    v_after: usize,
    state: &ImageCompareState,
) -> Element {
    let tokens = ctx.tokens;
    let mode_btn = |test_id: &str, text: &str, mode: ImageCompareMode| {
        let selected = state.mode == mode;
        small_button(
            ctx,
            test_id,
            text,
            if selected {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            },
            None,
            action(ImageCompareAction::SetMode(mode)),
        )
        .with_selected(selected)
    };
    let mut bar = split_wrapping_row(8.0)
        .with_background(tokens.bg_surface)
        .child(
            text_line(
                format!("Comparing v{v_before} → v{v_after}"),
                tokens.size_sm,
                tokens.text_primary,
            )
            .with_test_id("compare-title")
            .ellipsis(),
        )
        .child(
            wrapping_row(6.0)
                .child(mode_btn(
                    "image-compare-side-by-side",
                    "Side by side",
                    ImageCompareMode::SideBySide,
                ))
                .child(mode_btn(
                    "image-compare-slider-mode",
                    "Slider",
                    ImageCompareMode::Slider,
                ))
                .child(mode_btn(
                    "image-compare-difference",
                    "Difference",
                    ImageCompareMode::Difference,
                ))
                .child(small_button(
                    ctx,
                    "compare-close",
                    "Close compare",
                    ButtonVariant::Secondary,
                    None,
                    action(ImageCompareAction::Close),
                )),
        );
    bar.style = bar.style.shrink(0.0).px(12.0).py(6.0);

    let (Some(before_src), Some(after_src)) = (image_source(before), image_source(after)) else {
        return Element::column(Role::Region)
            .with_test_id("artifact-compare")
            .with_style(LayoutStyle::column().w_full().grow(1.0).min_h(0.0))
            .child(bar)
            .child(empty_state(
                ctx,
                "image-compare-missing",
                "One of these image revisions has no image source.",
                "",
                Vec::new(),
            ));
    };

    let body = match state.mode {
        ImageCompareMode::SideBySide => {
            side_by_side(ctx, &before_src, &after_src, v_before, v_after)
        }
        ImageCompareMode::Slider => {
            slider_view(ctx, &before_src, &after_src, v_before, v_after, state.split)
        }
        ImageCompareMode::Difference => {
            difference_view(ctx, &before_src, &after_src, v_before, v_after)
        }
    };

    Element::column(Role::Region)
        .with_test_id("artifact-compare")
        .with_label(format!("Image comparison v{v_before} to v{v_after}"))
        .with_style(LayoutStyle::column().w_full().grow(1.0).min_h(0.0).clip())
        .child(bar)
        .child(body)
}

fn side_by_side(
    ctx: &RenderCtx<'_>,
    before_src: &str,
    after_src: &str,
    v_before: usize,
    v_after: usize,
) -> Element {
    Element::row(Role::Region)
        .with_test_id("image-compare-panes")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(1.0)
                .clip(),
        )
        .with_background(ctx.tokens.border_subtle)
        .child(image_pane(
            ctx,
            "compare-previous",
            format!("v{v_before} · Before"),
            before_src,
        ))
        .child(image_pane(
            ctx,
            "compare-current",
            format!("v{v_after} · After"),
            after_src,
        ))
}

fn image_pane(ctx: &RenderCtx<'_>, id: &str, title: String, source: &str) -> Element {
    let tokens = ctx.tokens;
    let mut picture = Element::image(source, NATURAL, ObjectFit::Contain)
        .with_test_id(format!("{id}-image"))
        .with_label(title.clone())
        .with_radius(tokens.radius_sm);
    picture.style.flex_grow = 1.0;
    picture.style.width = roger_layout::Dim::Percent(100.0);
    picture.style.min_height = roger_layout::Dim::Px(0.0);
    Element::column(Role::Region)
        .with_test_id(format!("{id}-pane"))
        .with_label(title.clone())
        .with_style(
            LayoutStyle::column()
                .w(0.0)
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0).px(12.0).py(6.0))
                .child(text_line(title, tokens.size_xs, tokens.text_muted)),
        )
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .padding(Edges::all(14.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .clip(),
                )
                .child(picture),
        )
}

fn corner_pill(ctx: &RenderCtx<'_>, text: String) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface.with_alpha(0.88))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(6.0)
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

fn slider_view(
    ctx: &RenderCtx<'_>,
    before_src: &str,
    after_src: &str,
    v_before: usize,
    v_after: usize,
    split: f32,
) -> Element {
    let tokens = ctx.tokens;
    let rail_w = if ctx.state.features.artifacts.rail {
        284.0
    } else {
        0.0
    };
    let stage_w = (ctx.viewport.width - rail_w - 64.0).clamp(320.0, 1240.0).floor();
    let stage_h = (ctx.viewport.height - 270.0).clamp(220.0, 660.0).floor();
    let split_x = (stage_w * split).round();

    let after_img = Element::image(after_src, NATURAL, ObjectFit::Contain)
        .with_test_id("image-compare-after")
        .with_label(format!("v{v_after} After"))
        .with_style(
            LayoutStyle::default()
                .w(stage_w)
                .h(stage_h)
                .pos_absolute(AbsoluteInset::tl(0.0, 0.0)),
        );
    let before_img = Element::image(before_src, NATURAL, ObjectFit::Contain)
        .with_test_id("image-compare-before")
        .with_label(format!("v{v_before} Before"))
        .with_style(LayoutStyle::default().w(stage_w).h(stage_h).shrink(0.0));
    let clipped_before = Element::row(Role::Region)
        .with_test_id("image-compare-clip")
        .with_style(
            LayoutStyle::row()
                .w(split_x)
                .h(stage_h)
                .pos_absolute(AbsoluteInset::tl(0.0, 0.0))
                .clip(),
        )
        .child(before_img);

    let line = Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .w(2.0)
                .h(stage_h)
                .pos_absolute(AbsoluteInset::tl(0.0, (split_x - 1.0).max(0.0))),
        )
        .with_background(tokens.accent_color);

    let handle_y = ((stage_h - 28.0) / 2.0).max(0.0);
    let handle_x = (split_x - 18.0).clamp(0.0, (stage_w - 36.0).max(0.0));
    let handle = Element::row(Role::Region)
        .with_test_id("image-compare-handle")
        .with_label("Drag to adjust split")
        .with_cursor(CursorKind::Grab)
        .draggable(IMAGE_COMPARE_SLIDER)
        .with_style(
            LayoutStyle::row()
                .w(36.0)
                .h(28.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .pos_absolute(AbsoluteInset::tl(handle_y, handle_x)),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.5, tokens.accent_color))
        .with_radius(14.0)
        .child(label("↔", 12.0, FontWeight::SemiBold, tokens.text_strong));

    let before_badge = Element::row(Role::Region)
        .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::tl(10.0, 10.0)))
        .child(corner_pill(ctx, format!("v{v_before} · Before")));
    let after_badge = Element::row(Role::Region)
        .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::tr(10.0, 10.0)))
        .child(corner_pill(ctx, format!("v{v_after} · After")));

    let frame = Element::container(Role::Region)
        .with_test_id("image-compare-slider-stage")
        .with_style(
            LayoutStyle::default()
                .w(stage_w)
                .h(stage_h)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(after_img)
        .child(clipped_before)
        .child(line)
        .child(handle)
        .child(before_badge)
        .child(after_badge);

    let pct = (split * 100.0).round() as u8;
    let preset = |id: &str, text: &str, value: f32| {
        let active = (split - value).abs() < 0.03;
        small_button(
            ctx,
            id,
            text,
            if active {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            },
            None,
            action(ImageCompareAction::SetSplit(value)),
        )
    };
    let mut footer = split_wrapping_row(8.0)
        .child(
            text_line(
                format!("Split {pct}% · drag handle or pick position"),
                tokens.size_xs,
                tokens.text_muted,
            )
            .ellipsis(),
        )
        .child(
            wrapping_row(6.0)
                .child(preset("image-split-25", "25%", 0.25))
                .child(preset("image-split-50", "50%", 0.50))
                .child(preset("image-split-75", "75%", 0.75)),
        );
    footer.style = footer.style.shrink(0.0);

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(Edges::all(16.0))
                .gap(10.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .child(frame)
        .child(footer)
}

fn difference_view(
    ctx: &RenderCtx<'_>,
    before_src: &str,
    after_src: &str,
    v_before: usize,
    v_after: usize,
) -> Element {
    let tokens = ctx.tokens;
    let diff_source = encode_image_diff_source(before_src, after_src);
    let mut picture = Element::image(diff_source, NATURAL, ObjectFit::Contain)
        .with_test_id("image-compare-diff-img")
        .with_label(format!("Pixel difference between v{v_before} and v{v_after}"))
        .with_radius(tokens.radius_sm);
    picture.style.flex_grow = 1.0;
    picture.style.width = roger_layout::Dim::Percent(100.0);
    picture.style.min_height = roger_layout::Dim::Px(0.0);

    let legend = Element::row(Role::Region)
        .with_test_id("image-compare-diff-legend")
        .with_style(
            LayoutStyle::row()
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                .with_background(Color::rgb(235.0 / 255.0, 64.0 / 255.0, 150.0 / 255.0))
                .with_radius(4.0),
        )
        .child(text_line(
            format!("Changed pixels highlighted · unchanged v{v_after} dimmed"),
            tokens.size_xs,
            tokens.text_muted,
        ));

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(Edges::all(16.0))
                .gap(10.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .child(picture)
        .child(legend)
}
