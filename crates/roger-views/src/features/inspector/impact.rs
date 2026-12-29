use crate::features::widgets::{
    banner, empty_state, icon_button, loading, small_button, text_line, wrapped,
};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CornerRadii, CursorKind, DiffAction, Edges, FontKind, FontWeight, IconKind,
    ImpactAction, InspectorTab, PaintCommand, Point, Rect, Role, ScrollAxis, Stroke, TextAlign,
    TextStyle, ThemeMode, UiAction, VectorPath,
};
use roger_kit::{
    badge, label, pannable, scroll_area, scroll_axis, split_wrapping_row, wrapping_row,
    ButtonVariant, Tone,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    GitDiffFile, OrchTask, ProjectCommand, ProjectRepoIndex, RepoDomainNode, ReviewCommand,
};
use roger_state::features::impact::{node_id, ImpactMap};
use roger_state::logic::review::change_impact::{ChangeKind, ChangeTotals, DomainImpact};
use roger_state::logic::review::domain_network::layers::layer_label;

const DRAWER_WIDTH: f32 = 320.0;
const CHROME_HEIGHT: f32 = 172.0;
const SINGLE_CENTER_OFFSET_Y: f32 = -38.0;
const MIN_FIT: f32 = 0.4;
const MAX_FIT: f32 = 1.05;
const ZOOM_STEP: f32 = 1.22;
const DOT_GRID_STEP: f32 = 24.0;

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let root = Element::column(Role::TabPanel)
        .with_test_id("impact-view")
        .with_label("Change Impact")
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip());
    let command = || ReviewCommand::Diff {
        task_id: task.id.clone(),
    };
    let Some(diff) = state.task_diffs.get(&task.id) else {
        return root.child(match state.load_error(command()) {
            Some(error) => {
                let retry = small_button(
                    ctx,
                    "impact-retry",
                    "Retry",
                    ButtonVariant::Secondary,
                    None,
                    DiffAction::Refresh(task.id.clone()).into(),
                );
                banner(
                    ctx,
                    "impact-error",
                    Tone::Danger,
                    "Couldn’t load change impact",
                    error,
                    vec![retry],
                )
            }
            None => loading(ctx, "impact-loading", "Loading change impact"),
        });
    };
    if !diff.available {
        let reason = diff
            .error
            .as_deref()
            .filter(|error| !error.is_empty())
            .unwrap_or("No git repository detected for this task.");
        return root.child(message(ctx, "impact-unavailable", reason));
    }
    if diff.files.is_empty() {
        return root.child(message(
            ctx,
            "impact-clean",
            "Working tree is clean — no changes to map.",
        ));
    }
    let map = state.features.impact.map.as_ref();
    let map = map.filter(|map| map.task_id == task.id);
    let Some((map, index)) = map.zip(state.impact_index(&task.id)) else {
        let indexing = state.is_loading(ProjectCommand::ReindexAll {})
            || state.is_loading(ProjectCommand::RepoIndexes {});
        if indexing {
            return root.child(loading(ctx, "impact-mapping", "Mapping repository domains"));
        }
        return root.child(unindexed(ctx, task));
    };
    let selected = state.features.impact.selected.as_deref();
    let selected = selected.and_then(|id| index.domains.iter().find(|domain| domain.id == id));
    let mut stage = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .align(Align::Stretch),
    );
    let drawer = selected.map_or(0.0, |_| DRAWER_WIDTH);
    let room = (
        ctx.viewport.width - drawer,
        ctx.viewport.height - CHROME_HEIGHT,
    );
    let (fit_w, fit_h) = if index.domains.len() == 1 {
        (285.0, 285.0)
    } else {
        (map.width, map.height)
    };
    let fit = (room.0 / fit_w)
        .min(room.1 / fit_h)
        .clamp(MIN_FIT, MAX_FIT);
    let scale = state
        .features
        .impact
        .zoom
        .map_or(fit, |percent| f32::from(percent) / 100.0);
    stage = stage.child(canvas(ctx, map, index, room, scale));
    if let Some(domain) = selected {
        stage = stage.child(details(ctx, task, map, index, domain));
    }
    let body = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .child(stage)
        .child(footer(ctx, scale));
    root.child(strip(ctx, task, map)).child(body)
}

fn message(ctx: &RenderCtx<'_>, test_id: &str, text: &str) -> Element {
    empty_state(ctx, test_id, text, "", Vec::new())
}

fn mini_btn(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: impl Into<String>,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let text = text.into();
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if hovered {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some(kind) = icon {
        el = el.child(Element::icon(kind, fg, 11.0));
    }
    el.child(label(text, tokens.size_2xs, FontWeight::Medium, fg))
}

fn open_diff(ctx: &RenderCtx<'_>, test_id: &str) -> Element {
    mini_btn(
        ctx,
        test_id,
        "Open Diff",
        Some(IconKind::GitCompare),
        UiAction::SelectInspectorTab(InspectorTab::Diff),
    )
    .with_tooltip("Open full diff for this change")
}

fn unindexed(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let index = small_button(
        ctx,
        "impact-index",
        "Index repositories",
        ButtonVariant::Primary,
        None,
        UiAction::Run(Box::new(ProjectCommand::ReindexAll {}.into())),
    );
    empty_state(
        ctx,
        "impact-unindexed",
        "Repository domains aren’t indexed yet",
        "Index repositories to visualize which domains and sub-domains this change touches.",
        vec![index, open_diff(ctx, &format!("impact-diff-{}", task.id))],
    )
}

fn tone(kind: ChangeKind) -> (Tone, &'static str) {
    match kind {
        ChangeKind::Added => (Tone::Success, "Added"),
        ChangeKind::Modified => (Tone::Warning, "Modified"),
        ChangeKind::Deleted => (Tone::Danger, "Deleted"),
    }
}

fn colour(ctx: &RenderCtx<'_>, kind: ChangeKind) -> Color {
    match kind {
        ChangeKind::Added => ctx.tokens.success,
        ChangeKind::Modified => ctx.tokens.spark,
        ChangeKind::Deleted => ctx.tokens.danger,
    }
}

fn layer_short(layer: &str) -> &'static str {
    match layer {
        "ui" => "UI",
        "api" => "API",
        "data" => "DATA",
        "infra" => "INFRA",
        "tools" => "TOOLS",
        "docs" => "DOCS",
        _ => "CORE",
    }
}

fn layer_color(layer: &str, tokens: &roger_core::ResolvedTokens) -> Color {
    match layer {
        "ui" => Color::rgb(138.0 / 255.0, 149.0 / 255.0, 240.0 / 255.0),
        "api" => Color::rgb(96.0 / 255.0, 182.0 / 255.0, 232.0 / 255.0),
        "data" => Color::rgb(196.0 / 255.0, 138.0 / 255.0, 240.0 / 255.0),
        "infra" => Color::rgb(232.0 / 255.0, 152.0 / 255.0, 108.0 / 255.0),
        "tools" => Color::rgb(112.0 / 255.0, 204.0 / 255.0, 168.0 / 255.0),
        "docs" => tokens.text_muted,
        _ => tokens.spark,
    }
}

fn delta(ctx: &RenderCtx<'_>, additions: usize, deletions: usize, size: f32) -> [Element; 2] {
    [
        text_line(format!("+{additions}"), size, ctx.tokens.success),
        text_line(format!("-{deletions}"), size, ctx.tokens.danger),
    ]
}

fn files_word(count: usize) -> &'static str {
    if count == 1 {
        "file"
    } else {
        "files"
    }
}

fn strip(ctx: &RenderCtx<'_>, task: &OrchTask, map: &ImpactMap) -> Element {
    let tokens = ctx.tokens;
    let impact = &map.impact;
    let branch = impact.branch.as_deref().unwrap_or(&impact.title);
    let summary = format!(
        "{} of {} domains · {} {}",
        impact.domains.len(),
        impact.total_domains,
        impact.total_files,
        files_word(impact.total_files),
    );
    let accent = tokens.spark;
    let mode_badge = Element::row(Role::Badge)
        .with_label("Change Impact")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(accent.with_alpha(0.14))
        .with_border(Border::new(1.0, accent.with_alpha(0.42)))
        .with_radius(tokens.radius_sm)
        .child(label("Change Impact", 10.5, FontWeight::SemiBold, accent));
    let branch_chip = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .max_w(280.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(1.0)
                .min_w(0.0)
                .clip(),
        )
        .with_tooltip(branch)
        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
        .child(
            Element::text(
                branch,
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_xs,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    let mut left = wrapping_row(6.0)
        .child(mode_badge)
        .child(branch_chip)
        .child(
            Element::text(
                summary.clone(),
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_xs,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        )
        .children(delta(
            ctx,
            impact.total_additions,
            impact.total_deletions,
            tokens.size_xs,
        ));
    if !impact.unmapped_files.is_empty() {
        left = left.child(
            small_button(
                ctx,
                "impact-unmapped",
                format!("+{} other", impact.unmapped_files.len()),
                ButtonVariant::Ghost,
                None,
                DiffAction::Filter {
                    task_id: task.id.clone(),
                    paths: paths_of(&impact.unmapped_files),
                    label: "Other repo files".to_string(),
                }
                .into(),
            )
            .with_tooltip("Files outside indexed domain globs — click to open in Diff"),
        );
    }
    let right = wrapping_row(6.0)
        .child(
            mini_btn(
                ctx,
                "impact-fit-changes",
                "Fit Impact",
                Some(IconKind::Crosshair),
                ImpactAction::Focus.into(),
            )
            .with_tooltip("Bring the changed domains into view"),
        )
        .child(open_diff(ctx, "impact-open-diff"));
    let mut bar = split_wrapping_row(8.0)
        .with_test_id("impact-summary")
        .with_label(format!(
            "{summary} +{} -{}",
            impact.total_additions, impact.total_deletions
        ))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, accent.with_alpha(0.36)))
        .with_radius(tokens.radius_md)
        .child(left)
        .child(right);
    bar.style = bar.style.shrink(0.0).padding(Edges::xy(11.0, 7.0));
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(12.0, 16.0, 0.0, 16.0)),
        )
        .child(bar)
}

fn footer(ctx: &RenderCtx<'_>, scale: f32) -> Element {
    let tokens = ctx.tokens;
    let mut legend = Element::row(Role::Region)
        .with_label("Legend")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(10.0, 5.0))
                .gap(11.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0);
    for (name, color) in [
        ("Added", tokens.success),
        ("Modified", tokens.warning),
        ("Deleted", tokens.danger),
        ("Untouched", tokens.text_muted),
    ] {
        let dot = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w(7.0).h(7.0).shrink(0.0))
            .with_background(color)
            .with_radius(3.5);
        legend = legend.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
                .child(dot)
                .child(text_line(name, tokens.size_2xs, tokens.text_muted)),
        );
    }
    let percent = (scale * 100.0).round();
    let zoom = |to: f32| ImpactAction::Zoom(Some(to.round() as u16)).into();
    let button = |id: &str,
                  text: Option<String>,
                  icon: Option<IconKind>,
                  mono: bool,
                  min_w: f32,
                  name: &str,
                  action: UiAction| {
        let hovered = ctx.is_hovered(id);
        let focused = ctx.is_focused(id);
        let fg = if hovered {
            tokens.text_strong
        } else if mono {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let mut style = LayoutStyle::row()
            .h(24.0)
            .min_w(min_w)
            .px(if text.is_some() { 6.0 } else { 0.0 })
            .gap(4.0)
            .shrink(0.0)
            .align(Align::Center)
            .justify(Justify::Center);
        if text.is_some() && !mono {
            style = style.px(8.0);
        }
        let mut el = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_tooltip(name)
            .with_style(style)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_radius(999.0)
            .with_action(action)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer);
        if let Some(kind) = icon {
            el = el.child(Element::icon(kind, fg, 11.0));
        }
        if let Some(text) = text {
            if mono {
                el = el.child(Element::text(
                    text,
                    TextStyle {
                        font: FontKind::Mono,
                        size: tokens.size_2xs,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: fg,
                        align: TextAlign::Center,
                        wrap: false,
                    },
                ));
            } else {
                el = el.child(label(text, tokens.size_2xs, FontWeight::Medium, fg));
            }
        }
        el
    };
    let sep = Element::container(Role::Separator)
        .with_style(
            LayoutStyle::default()
                .w(1.0)
                .h(12.0)
                .margin(Edges::xy(2.0, 0.0))
                .shrink(0.0),
        )
        .with_background(tokens.border_subtle);
    let controls = Element::row(Role::Region)
        .with_label("Canvas zoom controls")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(4.0, 3.0))
                .gap(2.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(999.0)
        .with_shadow(roger_core::Shadow {
            offset_x: 0.0,
            offset_y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.28),
        })
        .child(button(
            "impact-zoom-out",
            None,
            Some(IconKind::Minus),
            false,
            24.0,
            "Zoom out",
            zoom(percent / ZOOM_STEP),
        ))
        .child(button(
            "impact-zoom-reset",
            Some(format!("{percent}%")),
            None,
            true,
            42.0,
            &format!("Zoom {percent}%, click to reset to 100%"),
            zoom(100.0),
        ))
        .child(button(
            "impact-zoom-in",
            None,
            Some(IconKind::Plus),
            false,
            24.0,
            "Zoom in",
            zoom(percent * ZOOM_STEP),
        ))
        .child(sep)
        .child(button(
            "impact-zoom-fit",
            Some("Fit".into()),
            Some(IconKind::Scan),
            false,
            24.0,
            "Fit canvas to view",
            ImpactAction::Zoom(None).into(),
        ))
        .child(button(
            "impact-focus",
            Some("Impact".into()),
            Some(IconKind::Crosshair),
            false,
            24.0,
            "Focus changed domains",
            ImpactAction::Focus.into(),
        ));
    Element::column(Role::Region)
        .with_test_id("impact-footer")
        .with_label("Legend")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset {
                    top: None,
                    left: Some(16.0),
                    right: None,
                    bottom: Some(14.0),
                })
                .gap(6.0)
                .align(Align::Start),
        )
        .child(legend)
        .child(controls)
}

fn hub_radius(domain: &RepoDomainNode, degree: usize) -> f32 {
    (24.0 + (domain.file_count.max(1) as f32).sqrt() * 1.35 + (degree.min(4) as f32) * 1.6)
        .clamp(25.0, 38.0)
}

fn canvas(
    ctx: &RenderCtx<'_>,
    map: &ImpactMap,
    index: &ProjectRepoIndex,
    room: (f32, f32),
    scale: f32,
) -> Element {
    let tokens = ctx.tokens;
    let single = index.domains.len() == 1;
    let size = (map.width * scale, map.height * scale);
    let (width, height) = if single {
        (room.0, room.1)
    } else {
        (size.0.max(room.0), size.1.max(room.1))
    };
    let offset = ((width - size.0) / 2.0, (height - size.1) / 2.0);
    let centers: Vec<Point> = if single {
        vec![Point::new(
            width * 0.5,
            (height * 0.5 + SINGLE_CENTER_OFFSET_Y).max(80.0),
        )]
    } else {
        map.spots
            .iter()
            .map(|spot| Point::new(offset.0 + spot.x * scale, offset.1 + spot.y * scale))
            .collect()
    };
    let mut degrees = vec![0usize; index.domains.len()];
    for &(from, to) in &map.edges {
        if let Some(d) = degrees.get_mut(from) {
            *d += 1;
        }
        if let Some(d) = degrees.get_mut(to) {
            *d += 1;
        }
    }
    let radii: Vec<f32> = index
        .domains
        .iter()
        .enumerate()
        .map(|(i, d)| hub_radius(d, degrees[i]) * scale)
        .collect();

    let dot_color = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.06),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.08),
    };
    let step = DOT_GRID_STEP;
    let cols = (width / step).ceil() as usize;
    let rows = (height / step).ceil() as usize;
    let mut lines: Vec<PaintCommand> = Vec::with_capacity(cols * rows + map.edges.len() + 16);
    for r in 0..rows {
        let y = r as f32 * step + 12.0;
        for c in 0..cols {
            let x = c as f32 * step + 12.0;
            lines.push(PaintCommand::Rect {
                bounds: Rect::new(x, y, 1.5, 1.5),
                radii: CornerRadii::all(0.75),
                fill: dot_color,
                border: None,
                shadow: None,
            });
        }
    }

    let line = |from: Point, to: Point, stroke_w: f32, color: Color| PaintCommand::Path {
        path: VectorPath::default().move_to(from).line_to(to).into(),
        fill: None,
        stroke: Some(Stroke::new(stroke_w, color)),
    };
    for &(from, to) in &map.edges {
        if let (Some(&a), Some(&b)) = (centers.get(from), centers.get(to)) {
            let touched_edge = map.impact.domain(&index.domains[from].id).is_some()
                && map.impact.domain(&index.domains[to].id).is_some();
            let color = if touched_edge {
                tokens.spark.with_alpha(0.55)
            } else {
                tokens.border_subtle
            };
            lines.push(line(a, b, if touched_edge { 1.5 } else { 1.0 }, color));
        }
    }

    let mut sat_elements: Vec<Element> = Vec::new();
    for (idx, domain) in index.domains.iter().enumerate() {
        let Some(&center) = centers.get(idx) else {
            continue;
        };
        let r = radii[idx];
        let Some(touched) = map.impact.domain(&domain.id) else {
            continue;
        };
        let count = touched.submodules.len();
        for (si, sub) in touched.submodules.iter().enumerate() {
            let base_angle = -2.18_f32;
            let spread = if count <= 1 {
                0.0
            } else {
                (si as f32) * (std::f32::consts::TAU / count as f32)
            };
            let angle = base_angle + spread;
            let orbit = r + 30.0 * scale;
            let sat_r = 5.5 * scale;
            let sat_cx = center.x + angle.cos() * orbit;
            let sat_cy = center.y + angle.sin() * orbit;
            let sat_color = colour(ctx, sub.changes.kind());
            let start = Point::new(
                center.x + angle.cos() * (r + 2.0),
                center.y + angle.sin() * (r + 2.0),
            );
            let end = Point::new(
                sat_cx - angle.cos() * (sat_r + 2.0),
                sat_cy - angle.sin() * (sat_r + 2.0),
            );
            lines.push(line(start, end, 1.0, sat_color.with_alpha(0.65)));
            sat_elements.push(satellite(
                ctx,
                domain,
                sub,
                Point::new(sat_cx, sat_cy),
                sat_r,
                angle.cos() < 0.0,
                scale,
            ));
        }
    }

    let mut drawing = Element::drawing(lines)
        .with_style(LayoutStyle::column().absolute(Rect::new(0.0, 0.0, width, height)));
    drawing.test_id = Some("impact-edges".into());

    let mut sheet = Element::column(Role::Canvas)
        .with_label(format!("Domains of {}", index.repo_name))
        .with_style(LayoutStyle::column().w(width).h(height).shrink(0.0))
        .child(drawing)
        .children(sat_elements);
    for (idx, domain) in index.domains.iter().enumerate() {
        let Some(&center) = centers.get(idx) else {
            continue;
        };
        let touched = map.impact.domain(&domain.id);
        sheet = sheet.children(hub_node(ctx, domain, touched, center, radii[idx], scale));
    }
    let sheet = pannable(sheet.with_test_id("impact-sheet"), "impact-canvas");
    let area = scroll_area(ctx.ui, "impact-canvas", tokens).child(sheet);
    let mut area = scroll_axis(area, ScrollAxis::Both);
    area.style.flex_grow = 1.0;
    area.style.min_width = Dim::Px(0.0);
    area
}

fn satellite(
    ctx: &RenderCtx<'_>,
    domain: &RepoDomainNode,
    sub: &roger_state::logic::review::change_impact::SubmoduleImpact,
    center: Point,
    radius: f32,
    align_left: bool,
    scale: f32,
) -> Element {
    let tokens = ctx.tokens;
    let color = colour(ctx, sub.changes.kind());
    let dot_d = (radius * 2.0).max(8.0);
    let halo_d = dot_d + 4.0;
    let dot = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(halo_d)
                .h(halo_d)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(color.with_alpha(0.20))
        .with_radius(halo_d * 0.5)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(dot_d).h(dot_d).shrink(0.0))
                .with_background(color.with_alpha(0.45))
                .with_border(Border::new(1.25, color))
                .with_radius(dot_d * 0.5),
        );
    let text = if sub.emerging {
        format!("+ {}", sub.label)
    } else {
        sub.label.clone()
    };
    let mut chip = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 1.0))
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, color.with_alpha(0.45)))
        .with_radius(5.0)
        .child(label(
            text,
            (10.0 * scale).max(9.0),
            FontWeight::Medium,
            if sub.emerging { color } else { tokens.text_strong },
        ));
    if sub.changes.additions > 0 {
        chip = chip.child(Element::text(
            format!("+{}", sub.changes.additions),
            TextStyle {
                font: FontKind::Mono,
                size: (9.5 * scale).max(8.5),
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.success,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if sub.changes.deletions > 0 {
        chip = chip.child(Element::text(
            format!("-{}", sub.changes.deletions),
            TextStyle {
                font: FontKind::Mono,
                size: (9.5 * scale).max(8.5),
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.danger,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    let chip_w = 110.0 * scale;
    let row_h = 20.0 * scale;
    let (x, row) = if align_left {
        (
            center.x - chip_w - 6.0 - halo_d * 0.5,
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .absolute(Rect::new(
                            center.x - chip_w - 6.0 - halo_d * 0.5,
                            center.y - row_h * 0.5,
                            chip_w + 6.0 + halo_d,
                            row_h,
                        ))
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::End),
                )
                .child(chip)
                .child(dot),
        )
    } else {
        (
            center.x - halo_d * 0.5,
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .absolute(Rect::new(
                            center.x - halo_d * 0.5,
                            center.y - row_h * 0.5,
                            chip_w + 6.0 + halo_d,
                            row_h,
                        ))
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::Start),
                )
                .child(dot)
                .child(chip),
        )
    };
    let _ = x;
    row.with_label(format!("{} sub-domain in {}", sub.label, domain.label))
}

fn layer(layer: &str) -> &str {
    layer_label(layer).unwrap_or(layer)
}

fn hub_node(
    ctx: &RenderCtx<'_>,
    domain: &RepoDomainNode,
    touched: Option<&DomainImpact>,
    center: Point,
    radius: f32,
    scale: f32,
) -> Vec<Element> {
    let tokens = ctx.tokens;
    let id = node_id(&domain.id);
    let selected = ctx.state.features.impact.selected.as_deref() == Some(&domain.id);
    let hovered = ctx.is_hovered(&id);
    let described = match touched {
        Some(touched) => {
            let count = touched.changes.file_count();
            format!(
                "{} domain, {}: {count} changed {}, +{} additions, -{} deletions",
                domain.label,
                tone(touched.changes.kind()).1,
                files_word(count),
                touched.changes.additions,
                touched.changes.deletions
            )
        }
        None => format!(
            "{} domain, {} {}",
            domain.label,
            domain.file_count,
            files_word(domain.file_count)
        ),
    };
    let accent_ink = match touched {
        Some(touched) => colour(ctx, touched.changes.kind()),
        None => layer_color(&domain.layer, tokens),
    };
    let border_color = if selected || ctx.is_focused(&id) {
        tokens.focus_ring
    } else if touched.is_some() || hovered {
        accent_ink
    } else {
        accent_ink.with_alpha(0.48)
    };
    let border_w = if touched.is_some() || selected { 2.0 } else { 1.5 };
    let fill = if touched.is_some() {
        accent_ink.with_alpha(if hovered { 0.24 } else { 0.16 })
    } else {
        accent_ink.with_alpha(if hovered { 0.19 } else { 0.11 })
    };
    let diameter = radius * 2.0;
    let halo_pad = 4.0;
    let halo_d = diameter + halo_pad * 2.0;

    let code_label = match touched {
        Some(t) if t.changes.kind() == ChangeKind::Added => "NEW",
        _ => layer_short(&domain.layer),
    };
    let stat_label = match touched {
        Some(t) => match t.changes.kind() {
            ChangeKind::Added => format!("+{}f", t.changes.file_count()),
            ChangeKind::Deleted => format!("-{}f", t.changes.file_count()),
            ChangeKind::Modified => format!("{}f", t.changes.file_count()),
        },
        None => format!("{}f", domain.file_count),
    };

    let next = (!selected).then(|| domain.id.clone());
    let circle = Element::column(Role::Button)
        .with_test_id(id.clone())
        .with_label(described)
        .with_style(
            LayoutStyle::column()
                .w(diameter)
                .h(diameter)
                .gap(1.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(fill)
        .with_border(Border::new(border_w, border_color))
        .with_radius(diameter * 0.5)
        .with_action(ImpactAction::Select(next).into())
        .with_focusable(true)
        .with_focused(ctx.is_focused(&id))
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(
            Element::text(
                code_label,
                TextStyle {
                    font: FontKind::Mono,
                    size: (8.5 * scale).max(7.5),
                    weight: FontWeight::SemiBold,
                    line_height: 1.1,
                    color: accent_ink,
                    align: TextAlign::Center,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.05),
        )
        .child(Element::text(
            stat_label,
            TextStyle {
                font: FontKind::Mono,
                size: (9.5 * scale).max(8.5),
                weight: if touched.is_some() {
                    FontWeight::Bold
                } else {
                    FontWeight::Regular
                },
                line_height: 1.1,
                color: if touched.is_some() {
                    tokens.text_strong
                } else {
                    tokens.text_muted
                },
                align: TextAlign::Center,
                wrap: false,
            },
        ));

    let halo_bg = if touched.is_some() || hovered || selected {
        border_color.with_alpha(0.18)
    } else {
        Color::TRANSPARENT
    };
    let wrapped_circle = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .absolute(Rect::new(
                    center.x - halo_d * 0.5,
                    center.y - halo_d * 0.5,
                    halo_d,
                    halo_d,
                ))
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(halo_bg)
        .with_radius(halo_d * 0.5)
        .child(circle);

    let caption_w = 160.0 * scale;
    let caption = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .absolute(Rect::new(
                    center.x - caption_w * 0.5,
                    center.y + radius + 7.0 * scale,
                    caption_w,
                    20.0 * scale,
                ))
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 1.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if touched.is_some() {
                    tokens.bg_elevated
                } else {
                    tokens.bg_chat.with_alpha(0.82)
                })
                .with_border(Border::new(
                    1.0,
                    if touched.is_some() {
                        tokens.border_medium
                    } else {
                        Color::TRANSPARENT
                    },
                ))
                .with_radius(6.0)
                .child(label(
                    domain.label.clone(),
                    (11.5 * scale).max(10.0),
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )),
        );

    let mut parts = vec![wrapped_circle, caption];
    if let Some(touched) = touched {
        let mut pill = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(7.0, 1.0))
                    .gap(5.0)
                    .shrink(0.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, accent_ink.with_alpha(0.42)))
            .with_radius(999.0);
        if touched.changes.additions > 0 {
            pill = pill.child(Element::text(
                format!("+{}", touched.changes.additions),
                TextStyle {
                    font: FontKind::Mono,
                    size: (9.5 * scale).max(8.5),
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.success,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
        }
        if touched.changes.deletions > 0 {
            pill = pill.child(Element::text(
                format!("-{}", touched.changes.deletions),
                TextStyle {
                    font: FontKind::Mono,
                    size: (9.5 * scale).max(8.5),
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.danger,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
        }
        if touched.changes.additions == 0 && touched.changes.deletions == 0 {
            pill = pill.child(Element::text(
                format!("{}f", touched.changes.file_count()),
                TextStyle {
                    font: FontKind::Mono,
                    size: (9.5 * scale).max(8.5),
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
        }
        parts.push(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .absolute(Rect::new(
                            center.x - caption_w * 0.5,
                            center.y + radius + 29.0 * scale,
                            caption_w,
                            18.0 * scale,
                        ))
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(pill),
        );
    }
    parts
}

fn heading(ctx: &RenderCtx<'_>, text: impl Into<String>) -> Element {
    let tokens = ctx.tokens;
    label(
        text,
        tokens.size_xs,
        FontWeight::SemiBold,
        tokens.text_muted,
    )
    .with_letter_spacing_em(0.05)
}

fn facts(ctx: &RenderCtx<'_>, cells: [(&str, String, Color); 3]) -> Element {
    let tokens = ctx.tokens;
    let mut row = roger_kit::hstack(12.0);
    for (name, value, color) in cells {
        row = row.child(
            Element::column(Role::ListItem)
                .with_label(format!("{name}: {value}"))
                .with_style(LayoutStyle::column().grow(1.0).gap(2.0))
                .child(text_line(name, tokens.size_xs, tokens.text_muted))
                .child(text_line(value, tokens.size_sm, color)),
        );
    }
    row
}

fn details(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    map: &ImpactMap,
    index: &ProjectRepoIndex,
    domain: &RepoDomainNode,
) -> Element {
    let tokens = ctx.tokens;
    let touched = map.impact.domain(&domain.id);
    let chosen = ctx.state.features.impact.submodule.as_deref();
    let chosen = touched.zip(chosen).and_then(|(d, id)| d.submodule(id));
    let mut kicker = wrapping_row(6.0)
        .child(badge(index.repo_name.clone(), Tone::Muted, tokens))
        .child(badge(layer(&domain.layer).to_string(), Tone::Muted, tokens));
    if let Some(touched) = touched {
        let (tone, name) = tone(touched.changes.kind());
        kicker = kicker.child(badge(name, tone, tokens).with_test_id("impact-state"));
    }
    let close = icon_button(
        ctx,
        "impact-close",
        "Close domain inspector",
        IconKind::X,
        ImpactAction::Select(None).into(),
    );
    let mut body = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w_full()
            .min_w(0.0)
            .shrink(0.0)
            .px(14.0)
            .py(12.0)
            .gap(10.0),
    );
    body = body.child(kicker).child(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .child(
                label(
                    domain.label.clone(),
                    tokens.size_base,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                )
                .ellipsis(),
            )
            .child(roger_kit::spacer())
            .child(close),
    );
    match touched {
        Some(touched) => {
            let changes: &ChangeTotals = chosen.map_or(&touched.changes, |sub| &sub.changes);
            body = body.child(heading(ctx, "Change Impact")).child(facts(
                ctx,
                [
                    (
                        "Files",
                        touched.changes.file_count().to_string(),
                        tokens.text_primary,
                    ),
                    (
                        "Added",
                        format!("+{}", touched.changes.additions),
                        tokens.success,
                    ),
                    (
                        "Removed",
                        format!("-{}", touched.changes.deletions),
                        tokens.danger,
                    ),
                ],
            ));
            if let Some(sub) = chosen {
                let all = small_button(
                    ctx,
                    "impact-show-all",
                    "Show all",
                    ButtonVariant::Ghost,
                    None,
                    ImpactAction::Submodule(None).into(),
                );
                body = body.child(
                    split_wrapping_row(6.0)
                        .child(
                            text_line(
                                format!("Sub-domain: {}", sub.label),
                                tokens.size_xs,
                                tokens.text_secondary,
                            )
                            .ellipsis(),
                        )
                        .child(all),
                );
            }
            body = body.child(heading(
                ctx,
                format!("Changed Files ({})", changes.files.len()),
            ));
            for file in &changes.files {
                body = body.child(file_row(ctx, task, file));
            }
            if !changes.files.is_empty() {
                let scope = chosen.map_or_else(
                    || domain.label.clone(),
                    |sub| format!("{} · {}", domain.label, sub.label),
                );
                body = body.child(wrapping_row(6.0).child(small_button(
                    ctx,
                    "impact-filter-diff",
                    format!("Filter Diff to {scope} ({})", changes.files.len()),
                    ButtonVariant::Secondary,
                    Some(IconKind::GitCompare),
                    DiffAction::Filter {
                        task_id: task.id.clone(),
                        paths: paths_of(&changes.files),
                        label: scope,
                    }
                    .into(),
                )));
            }
            if !touched.submodules.is_empty() {
                body = body.child(heading(ctx, "Affected Sub-modules"));
                for sub in &touched.submodules {
                    let active = chosen.is_some_and(|chosen| chosen.id == sub.id);
                    let next = (!active).then(|| sub.id.clone());
                    let mark = if sub.emerging { "+ " } else { "" };
                    body = body.child(
                        wrapping_row(6.0).child(
                            small_button(
                                ctx,
                                &format!("impact-sub-{}", sub.id),
                                format!("{mark}{} · {}f", sub.label, sub.changes.file_count()),
                                if active {
                                    ButtonVariant::Secondary
                                } else {
                                    ButtonVariant::Ghost
                                },
                                None,
                                ImpactAction::Submodule(next).into(),
                            )
                            .with_selected(active),
                        ),
                    );
                }
            }
        }
        None => {
            body = body.child(
                wrapped(
                    "0 files changed in this domain for the selected change.",
                    tokens.size_sm,
                    tokens.text_muted,
                )
                .with_test_id("impact-untouched"),
            );
        }
    }
    body = body.child(heading(ctx, "Architecture Context"));
    if !domain.summary.is_empty() {
        body = body.child(wrapped(
            domain.summary.clone(),
            tokens.size_sm,
            tokens.text_secondary,
        ));
    }
    body = body.child(facts(
        ctx,
        [
            ("Files", domain.file_count.to_string(), tokens.text_primary),
            (
                "Your cadence",
                format!("{} / 30d", domain.personal_commits_30d),
                tokens.text_primary,
            ),
            (
                "Commits",
                format!("{} / 30d", domain.total_commits_30d),
                tokens.text_primary,
            ),
        ],
    ));
    for glob in domain.globs.iter().take(3) {
        body = body.child(text_line(glob.clone(), tokens.size_xs, tokens.text_muted).ellipsis());
    }
    let connected: Vec<&RepoDomainNode> = index
        .edges
        .iter()
        .filter_map(|edge| match () {
            () if edge.from == domain.id => Some(&edge.to),
            () if edge.to == domain.id => Some(&edge.from),
            () => None,
        })
        .filter_map(|id| index.domains.iter().find(|other| other.id == *id))
        .collect();
    if !connected.is_empty() {
        body = body.child(heading(ctx, "Connected Domains"));
        for other in connected {
            body = body.child(wrapping_row(6.0).child(small_button(
                ctx,
                &format!("impact-connected-{}", other.id),
                other.label.clone(),
                ButtonVariant::Ghost,
                None,
                ImpactAction::Select(Some(other.id.clone())).into(),
            )));
        }
    }
    let mut scroller = scroll_area(ctx.ui, "impact-details", tokens).child(body);
    scroller.style.flex_grow = 1.0;
    Element::column(Role::Region)
        .with_test_id("impact-domain-inspector")
        .with_label(format!("{} domain inspector", domain.label))
        .with_style(
            LayoutStyle::column()
                .w(DRAWER_WIDTH)
                .shrink(0.0)
                .min_h(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .on_escape(ImpactAction::Select(None).into())
        .child(scroller)
}

fn paths_of(files: &[GitDiffFile]) -> Vec<String> {
    files.iter().map(|file| file.path.clone()).collect()
}

fn file_row(ctx: &RenderCtx<'_>, task: &OrchTask, file: &GitDiffFile) -> Element {
    let tokens = ctx.tokens;
    let (folder, name) = match file.path.rsplit_once('/') {
        Some((folder, name)) => (folder, name),
        None => ("", file.path.as_str()),
    };
    let status = match ChangeKind::from_git_status(&file.status) {
        _ if file.status.trim().starts_with(['R', 'r']) => ("R", tokens.text_secondary),
        ChangeKind::Added => ("A", tokens.success),
        ChangeKind::Modified => ("M", tokens.warning),
        ChangeKind::Deleted => ("D", tokens.danger),
    };
    let id = format!("impact-file-{}", file.path);
    let mut words = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
        .child(text_line(name, tokens.size_sm, tokens.text_primary).ellipsis());
    if !folder.is_empty() {
        words = words.child(text_line(folder, tokens.size_xs, tokens.text_muted).ellipsis());
    }
    let mut row = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(format!("Jump to {} in Diff", file.path))
        .with_tooltip(format!("Jump to {} in Diff", file.path))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .px(6.0)
                .py(3.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_radius(tokens.radius_md)
        .with_action(
            DiffAction::Show {
                task_id: task.id.clone(),
                path: file.path.clone(),
            }
            .into(),
        )
        .with_focusable(true)
        .with_focused(ctx.is_focused(&id))
        .with_cursor(roger_core::CursorKind::Pointer)
        .child(label(status.0, tokens.size_xs, FontWeight::Bold, status.1))
        .child(words);
    if file.additions > 0 {
        let added = format!("+{}", file.additions);
        row = row.child(
            text_line(added, tokens.size_xs, tokens.success)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    if file.deletions > 0 {
        let removed = format!("-{}", file.deletions);
        row = row.child(
            text_line(removed, tokens.size_xs, tokens.danger)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    if ctx.is_hovered(&id) {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}
