use crate::features::widgets::{
    banner, empty_state, icon_button, loading, small_button, text_line, wrapped,
};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DiffAction, Edges, FontKind, FontWeight, IconKind, ImpactAction,
    InspectorTab, PaintCommand, Point, Rect, Role, ScrollAxis, Stroke, TextAlign, TextStyle,
    ThemeMode, UiAction, VectorPath,
};
use roger_kit::{badge, label, pannable, scroll_area, scroll_axis, ButtonVariant, Tone};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    GitDiffFile, OrchTask, ProjectCommand, ProjectRepoIndex, RepoDomainNode, ReviewCommand,
};
use roger_state::features::impact::{
    node_id, ImpactMap, HUB_HEIGHT, HUB_WIDTH, NODE_HEIGHT, NODE_WIDTH,
};
use roger_state::logic::review::change_impact::{ChangeKind, ChangeTotals, DomainImpact};
use roger_state::logic::review::domain_network::layers::layer_label;

const DRAWER_WIDTH: f32 = 320.0;
const CHROME_HEIGHT: f32 = 200.0;
const MIN_FIT: f32 = 0.4;
const ZOOM_STEP: f32 = 1.22;
const CARD_CHIPS: usize = 3;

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
    let fit = (room.0 / map.width)
        .min(room.1 / map.height)
        .clamp(MIN_FIT, 1.0);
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

fn amber(theme: ThemeMode) -> Color {
    match theme {
        ThemeMode::Dark => Color::rgb(217.0 / 255.0, 155.0 / 255.0, 82.0 / 255.0),
        ThemeMode::Light => Color::rgb(158.0 / 255.0, 101.0 / 255.0, 29.0 / 255.0),
    }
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
        ChangeKind::Modified => ctx.tokens.warning,
        ChangeKind::Deleted => ctx.tokens.danger,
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
    let accent = amber(tokens.theme);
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
    let mut row = Element::row(Role::Region)
        .with_test_id("impact-summary")
        .with_label(format!(
            "{summary} +{} -{}",
            impact.total_additions, impact.total_deletions
        ))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(11.0, 7.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, accent.with_alpha(0.36)))
        .with_radius(tokens.radius_md)
        .child(mode_badge)
        .child(branch_chip)
        .child(Element::text(
            summary,
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_xs,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_secondary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .children(delta(
            ctx,
            impact.total_additions,
            impact.total_deletions,
            tokens.size_xs,
        ));
    if !impact.unmapped_files.is_empty() {
        row = row.child(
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
    let bar = row
        .child(roger_kit::spacer())
        .child(
            mini_btn(
                ctx,
                "impact-fit-changes",
                "Fit Impact",
                Some(IconKind::Orbit),
                ImpactAction::Focus.into(),
            )
            .with_tooltip("Bring the changed domains into view"),
        )
        .child(open_diff(ctx, "impact-open-diff"));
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
    let button = |id: &str, text: String, name: &str, action: UiAction| {
        let hovered = ctx.is_hovered(id);
        let focused = ctx.is_focused(id);
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_tooltip(name)
            .with_style(
                LayoutStyle::row()
                    .h(22.0)
                    .px(7.0)
                    .shrink(0.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_radius(999.0)
            .with_action(action)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .child(label(
                text,
                tokens.size_2xs,
                FontWeight::Medium,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            ))
    };
    let sep = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h(12.0).shrink(0.0))
        .with_background(tokens.border_subtle);
    let controls = Element::row(Role::Region)
        .with_label("Canvas zoom controls")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 4.0))
                .gap(2.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(button(
            "impact-zoom-out",
            "−".into(),
            "Zoom out",
            zoom(percent / ZOOM_STEP),
        ))
        .child(button(
            "impact-zoom-reset",
            format!("{percent}%"),
            &format!("Zoom {percent}%, click to reset to 100%"),
            zoom(100.0),
        ))
        .child(button(
            "impact-zoom-in",
            "+".into(),
            "Zoom in",
            zoom(percent * ZOOM_STEP),
        ))
        .child(sep)
        .child(button(
            "impact-zoom-fit",
            "Fit".into(),
            "Fit canvas to view",
            ImpactAction::Zoom(None).into(),
        ))
        .child(button(
            "impact-focus",
            "Impact".into(),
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
                .gap(8.0)
                .align(Align::Start),
        )
        .child(legend)
        .child(controls)
}

fn canvas(
    ctx: &RenderCtx<'_>,
    map: &ImpactMap,
    index: &ProjectRepoIndex,
    room: (f32, f32),
    scale: f32,
) -> Element {
    let tokens = ctx.tokens;
    let size = (map.width * scale, map.height * scale);
    let (width, height) = (size.0.max(room.0), size.1.max(room.1));
    let offset = ((width - size.0) / 2.0, (height - size.1) / 2.0);
    let point = |x: f32, y: f32| Point::new(offset.0 + x * scale, offset.1 + y * scale);
    let around = |x: f32, y: f32, w: f32, h: f32| {
        let corner = point(x - w / 2.0, y - h / 2.0);
        Rect::new(corner.x, corner.y, w * scale, h * scale)
    };
    let line = |from: Point, to: Point, width: f32, color: Color| PaintCommand::Path {
        path: VectorPath::default().move_to(from).line_to(to).into(),
        fill: None,
        stroke: Some(Stroke::new(width, color)),
    };
    let hub = point(map.hub.x, map.hub.y);
    let mut lines: Vec<PaintCommand> = map
        .spots
        .iter()
        .zip(&index.domains)
        .map(|(spot, domain)| {
            let to = point(spot.x, spot.y);
            match map.impact.domain(&domain.id) {
                Some(touched) => line(hub, to, 2.0, colour(ctx, touched.changes.kind())),
                None => line(hub, to, 1.0, tokens.border_subtle),
            }
        })
        .collect();
    let spot = |at: usize| map.spots.get(at).map(|spot| point(spot.x, spot.y));
    lines.extend(map.edges.iter().filter_map(|&(from, to)| {
        let color = tokens.accent_color.with_alpha(0.45);
        Some(line(spot(from)?, spot(to)?, 1.0, color))
    }));
    let mut drawing = Element::drawing(lines)
        .with_style(LayoutStyle::column().absolute(Rect::new(0.0, 0.0, width, height)));
    drawing.test_id = Some("impact-edges".into());

    let repo = around(map.hub.x, map.hub.y, HUB_WIDTH, HUB_HEIGHT);
    let hub = Element::column(Role::Region)
        .with_test_id("impact-repo")
        .with_label(index.repo_name.clone())
        .with_style(
            LayoutStyle::column()
                .absolute(repo)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .with_background(tokens.bg_surface_active)
        .with_border(Border::new(1.0, tokens.accent_color))
        .with_radius(tokens.radius_md)
        .child(label(
            index.repo_name.clone(),
            tokens.size_base * scale,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));

    let mut sheet = Element::column(Role::Canvas)
        .with_label(format!("Domains of {}", index.repo_name))
        .with_style(LayoutStyle::column().w(width).h(height).shrink(0.0))
        .child(drawing)
        .child(hub);
    for (spot, domain) in map.spots.iter().zip(&index.domains) {
        let bounds = around(spot.x, spot.y, NODE_WIDTH, NODE_HEIGHT);
        let touched = map.impact.domain(&domain.id);
        sheet = sheet.child(card(ctx, domain, touched, bounds, scale));
    }
    let sheet = pannable(sheet.with_test_id("impact-sheet"), "impact-canvas");
    let area = scroll_area(ctx.ui, "impact-canvas", tokens).child(sheet);
    let mut area = scroll_axis(area, ScrollAxis::Both);
    area.style.flex_grow = 1.0;
    area.style.min_width = Dim::Px(0.0);
    area
}

fn layer(layer: &str) -> &str {
    layer_label(layer).unwrap_or(layer)
}

fn card(
    ctx: &RenderCtx<'_>,
    domain: &RepoDomainNode,
    touched: Option<&DomainImpact>,
    bounds: Rect,
    scale: f32,
) -> Element {
    let tokens = ctx.tokens;
    let id = node_id(&domain.id);
    let selected = ctx.state.features.impact.selected.as_deref() == Some(&domain.id);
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
    let border = match touched {
        _ if selected || ctx.is_focused(&id) => Border::new(2.0, tokens.focus_ring),
        Some(touched) => Border::new(2.0, colour(ctx, touched.changes.kind())),
        None => Border::new(1.0, tokens.border_subtle),
    };
    let size = |points: f32| points * scale;
    let next = (!selected).then(|| domain.id.clone());
    let mut card = Element::column(Role::Button)
        .with_test_id(id.clone())
        .with_label(described)
        .with_style(
            LayoutStyle::column()
                .absolute(bounds)
                .px(size(10.0))
                .py(size(8.0))
                .gap(size(4.0))
                .clip(),
        )
        .with_background(if ctx.is_hovered(&id) {
            tokens.bg_surface_hover
        } else if touched.is_some() {
            tokens.bg_surface
        } else {
            tokens.bg_chat
        })
        .with_border(border)
        .with_radius(tokens.radius_md)
        .with_action(ImpactAction::Select(next).into())
        .with_focusable(true)
        .with_focused(ctx.is_focused(&id))
        .with_selected(selected)
        .with_cursor(roger_core::CursorKind::Pointer)
        .child(label(
            domain.label.clone(),
            size(tokens.size_sm),
            FontWeight::SemiBold,
            if touched.is_some() {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ))
        .child(text_line(
            layer(&domain.layer).to_string(),
            size(tokens.size_xs),
            tokens.text_muted,
        ));
    let mut facts = roger_kit::hstack(size(6.0));
    match touched {
        Some(touched) => {
            let count = touched.changes.file_count();
            facts = facts
                .children(delta(
                    ctx,
                    touched.changes.additions,
                    touched.changes.deletions,
                    size(tokens.size_xs),
                ))
                .child(text_line(
                    format!("{count} {}", files_word(count)),
                    size(tokens.size_xs),
                    tokens.text_secondary,
                ));
        }
        None => {
            facts = facts.child(text_line(
                format!("{} {}", domain.file_count, files_word(domain.file_count)),
                size(tokens.size_xs),
                tokens.text_muted,
            ));
        }
    }
    card = card.child(facts);
    let subs: Vec<String> = match touched {
        Some(touched) => touched
            .submodules
            .iter()
            .map(|sub| {
                let mark = if sub.emerging { "+ " } else { "" };
                format!("{mark}{}", sub.label)
            })
            .collect(),
        None => domain
            .submodules
            .iter()
            .map(|sub| sub.label.clone())
            .collect(),
    };
    if !subs.is_empty() {
        let shown = subs[..subs.len().min(CARD_CHIPS)].join(" · ");
        let more = match subs.len().saturating_sub(CARD_CHIPS) {
            0 => String::new(),
            count => format!(" +{count}"),
        };
        card = card.child(text_line(
            format!("{shown}{more}"),
            size(tokens.size_xs),
            tokens.text_muted,
        ));
    }
    card
}

fn heading(ctx: &RenderCtx<'_>, text: impl Into<String>) -> Element {
    let tokens = ctx.tokens;
    label(
        text,
        tokens.size_xs,
        FontWeight::SemiBold,
        tokens.text_muted,
    )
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
    let mut kicker = roger_kit::hstack(6.0)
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
            .shrink(0.0)
            .px(14.0)
            .py(12.0)
            .gap(10.0),
    );
    body = body.child(kicker).child(
        roger_kit::hstack(8.0)
            .child(label(
                domain.label.clone(),
                tokens.size_base,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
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
                    roger_kit::hstack(8.0)
                        .child(text_line(
                            format!("Sub-domain: {}", sub.label),
                            tokens.size_xs,
                            tokens.text_secondary,
                        ))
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
                body = body.child(
                    roger_kit::hstack(0.0).child(small_button(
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
                    )),
                );
            }
            if !touched.submodules.is_empty() {
                body = body.child(heading(ctx, "Affected Sub-modules"));
                for sub in &touched.submodules {
                    let active = chosen.is_some_and(|chosen| chosen.id == sub.id);
                    let next = (!active).then(|| sub.id.clone());
                    let mark = if sub.emerging { "+ " } else { "" };
                    body = body.child(
                        roger_kit::hstack(0.0).child(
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
        body = body.child(text_line(glob.clone(), tokens.size_xs, tokens.text_muted));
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
            body = body.child(roger_kit::hstack(0.0).child(small_button(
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
        .child(text_line(name, tokens.size_sm, tokens.text_primary));
    if !folder.is_empty() {
        words = words.child(text_line(folder, tokens.size_xs, tokens.text_muted));
    }
    let mut row = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(format!("Jump to {} in Diff", file.path))
        .with_tooltip(format!("Jump to {} in Diff", file.path))
        .with_style(
            LayoutStyle::row()
                .w_full()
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
        row = row.child(text_line(added, tokens.size_xs, tokens.success));
    }
    if file.deletions > 0 {
        let removed = format!("-{}", file.deletions);
        row = row.child(text_line(removed, tokens.size_xs, tokens.danger));
    }
    if ctx.is_hovered(&id) {
        row = row.with_background(tokens.bg_surface_hover);
    }
    row
}
