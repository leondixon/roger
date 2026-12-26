use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    InspectorTab, ResolvedTokens, Role, Shadow, TextAlign, TextStyle, ThemeMode,
    UiAction,
};
use roger_kit::{
    label, paragraph, spacer,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::AppState;

pub(crate) fn build_center_body(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let (padding, inner) = match state.inspector_tab {
        InspectorTab::Activity
        | InspectorTab::Run
        | InspectorTab::Diff
        | InspectorTab::ReviewGuide
        | InspectorTab::Artifacts => {
            (Edges::zero(), Element::column(Role::Region))
        }
        InspectorTab::Impact => (
            Edges::new(14.0, 16.0, 8.0, 16.0),
            build_impact_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
    };

    Element::column(Role::TabPanel)
        .with_label(state.inspector_tab.label())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .padding(padding)
                .align(Align::Center)
                .clip(),
        )
        .child(inner)
}

fn build_impact_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let live_diff = task
        .and_then(|t| state.task_diffs.get(&t.id))
        .filter(|d| d.available);
    let branch_name = live_diff
        .and_then(|d| d.branch.as_deref())
        .filter(|b| !b.is_empty())
        .or_else(|| task.and_then(|t| t.branch.as_deref()).filter(|b| !b.is_empty()))
        .unwrap_or(if is_demo {
            "roger/discount-codes-126e37"
        } else {
            "main"
        });
    let zoom = state.impact_zoom_pct;
    let zoom_scale = (f32::from(zoom) / 105.0).clamp(0.65, 1.45);
    let is_light = state.theme == ThemeMode::Light || tokens.theme == ThemeMode::Light;

    let impact_pill = Element::row(Role::Badge)
        .with_label("Change Impact")
        .with_style(
            LayoutStyle::row()
                .px(9.0)
                .py(3.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.spark.with_alpha(0.14))
        .with_border(Border::new(1.0, tokens.spark.with_alpha(0.5)))
        .with_radius(6.0)
        .child(label(
            "Change Impact",
            11.0,
            FontWeight::SemiBold,
            tokens.spark,
        ));

    let fit_hovered = hovered_test_id == Some("inspector-impact-fit");
    let fit_focused = focused_test_id == Some("inspector-impact-fit");
    let fit_btn = Element::row(Role::Button)
        .with_test_id("inspector-impact-fit")
        .with_label("Fit Impact")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if fit_hovered {
            tokens.bg_surface_hover
        } else if zoom == 105 {
            tokens.bg_surface_active
        } else {
            tokens.bg_chat
        })
        .with_border(if fit_focused {
            Border::new(1.5, tokens.focus_ring)
        } else {
            Border::new(1.0, tokens.border_subtle)
        })
        .with_radius(6.0)
        .with_action(UiAction::SetImpactZoom(105))
        .with_focusable(true)
        .with_focused(fit_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Orbit, tokens.text_secondary, 11.5))
        .child(label(
            "Fit Impact",
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let open_diff_hovered = hovered_test_id == Some("inspector-impact-open-diff");
    let open_diff_btn = Element::row(Role::Button)
        .with_test_id("inspector-impact-open-diff")
        .with_label("Open Diff")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if open_diff_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_chat
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .with_action(UiAction::SelectInspectorTab(InspectorTab::Diff))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::GitCompare,
            tokens.text_secondary,
            11.5,
        ))
        .child(label(
            "Open Diff",
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    if !is_demo {
        let repo_index =
            state.repo_index_for_project(task.and_then(|t| t.project_id.as_deref()));
        let total_add: usize = live_diff
            .map(|d| d.files.iter().map(|f| f.additions).sum())
            .unwrap_or(0);
        let total_del: usize = live_diff
            .map(|d| d.files.iter().map(|f| f.deletions).sum())
            .unwrap_or(0);
        let diff_file_count = live_diff.map_or(0, |d| d.files.len());

        let Some(repo_idx) = repo_index.filter(|r| !r.domains.is_empty()) else {
            let empty_banner = Element::row(Role::Region)
                .with_test_id("inspector-impact-card")
                .with_label("Change Impact")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .h(44.0)
                        .px(12.0)
                        .gap(9.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface.with_alpha(0.75))
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(8.0)
                .child(impact_pill)
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
                .child(Element::text(
                    branch_name,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(label(
                    "Repository not indexed yet",
                    11.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(spacer())
                .child(open_diff_btn);

            let empty_body = Element::column(Role::Region)
                .with_test_id("inspector-impact-empty")
                .with_label("Repository not indexed yet")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .max_w(520.0)
                        .padding(Edges::all(24.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(10.0)
                .child(Element::icon(IconKind::Share, tokens.text_muted, 18.0))
                .child(label(
                    "Repository not indexed yet",
                    13.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(paragraph(
                    "Index this repository in Roger to visualize codebase domains and change impact.",
                    12.0,
                    tokens.text_muted,
                    1.4,
                ));

            let empty_canvas = Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(empty_body);

            return Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .gap(10.0),
                )
                .child(empty_banner)
                .child(empty_canvas);
        };

        let domains = &repo_idx.domains;
        let visible_domains = domains.len().min(8);
        let mut live_banner = Element::row(Role::Region)
            .with_test_id("inspector-impact-card")
            .with_label("Change Impact")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(44.0)
                    .px(12.0)
                    .gap(9.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface.with_alpha(0.75))
            .with_border(Border::new(1.0, tokens.spark.with_alpha(0.42)))
            .with_radius(8.0)
            .child(impact_pill)
            .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
            .child(Element::text(
                branch_name,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(label(
                format!(
                    "{} domains · {} files",
                    domains.len(),
                    if diff_file_count > 0 {
                        diff_file_count
                    } else {
                        repo_idx.total_files
                    }
                ),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));

        if live_diff.is_some() {
            live_banner = live_banner
                .child(Element::text(
                    format!("+{total_add}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: tokens.success,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(Element::text(
                    format!("-{total_del}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
        }
        live_banner = live_banner.child(spacer()).child(fit_btn).child(open_diff_btn);

        let mut graph_stage = Element::container(Role::Canvas)
            .with_label("Domain impact graph")
            .with_style(LayoutStyle::default().w(580.0).h(340.0).shrink(0.0));

        let palette = [
            tokens.spark,
            tokens.accent_text,
            tokens.merged,
            tokens.success,
            tokens.warning,
        ];
        for (i, d) in domains.iter().take(visible_domains).enumerate() {
            let angle = (i as f32 / visible_domains.max(1) as f32) * std::f32::consts::TAU
                - std::f32::consts::FRAC_PI_2;
            let rx = 185.0 * zoom_scale.min(1.15);
            let ry = 108.0 * zoom_scale.min(1.15);
            let left = (290.0 + angle.cos() * rx - 56.0).clamp(6.0, 462.0);
            let top = (145.0 + angle.sin() * ry - 32.0).clamp(6.0, 236.0);
            let layer_tag = if d.layer.trim().is_empty() {
                "DOMAIN".to_string()
            } else {
                d.layer.trim().to_ascii_uppercase()
            };
            let files_tag = format!("{}f", d.file_count);
            let touched = live_diff.is_some_and(|diff| {
                diff.files.iter().any(|f| {
                    let p_lower = f.path.to_ascii_lowercase();
                    d.globs.iter().any(|g| {
                        let prefix = g.trim_end_matches('*').trim_end_matches('/');
                        !prefix.is_empty() && p_lower.contains(&prefix.to_ascii_lowercase())
                    }) || (!d.label.is_empty() && p_lower.contains(&d.label.to_ascii_lowercase()))
                })
            });
            let ring_color = if touched {
                tokens.spark
            } else {
                palette[i % palette.len()]
            };
            graph_stage = graph_stage.child(impact_domain_node(
                top,
                left,
                &layer_tag,
                &files_tag,
                &d.label,
                None,
                touched,
                is_light,
                zoom_scale,
                ring_color,
                tokens,
            ));
        }

        let live_canvas = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .clip(),
            )
            .child(graph_stage);

        return Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .gap(10.0),
            )
            .child(live_banner)
            .child(live_canvas);
    }

    let banner = Element::row(Role::Region)
        .with_test_id("inspector-impact-card")
        .with_label("Change Impact")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .px(12.0)
                .gap(9.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.75))
        .with_border(Border::new(1.0, tokens.spark.with_alpha(0.42)))
        .with_radius(8.0)
        .child(impact_pill)
        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
        .child(Element::text(
            branch_name,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(label(
            "2 of 4 domains · 2 files ·",
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(Element::text(
            "+33",
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.success,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(Element::text(
            "-7",
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.danger,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(spacer())
        .child(fit_btn)
        .child(open_diff_btn);

    let mut graph_stage = Element::container(Role::Canvas)
        .with_label("Domain impact graph")
        .with_style(
            LayoutStyle::default()
                .w(540.0)
                .h(320.0)
                .shrink(0.0),
        );

    let scale_pos = |top: f32, left: f32| -> (f32, f32) {
        let cy = 160.0;
        let cx = 270.0;
        let scaled_top = cy + (top - cy) * zoom_scale;
        let scaled_left = cx + (left - cx) * zoom_scale;
        (scaled_top, scaled_left)
    };

    let (core_t, core_l) = scale_pos(20.0, 200.0);
    let (tools_t, tools_l) = scale_pos(138.0, 96.0);
    let (data_t, data_l) = scale_pos(116.0, 344.0);
    let (infra_t, infra_l) = scale_pos(204.0, 230.0);

    let hi_circle = (64.0 * zoom_scale).clamp(40.0, 88.0);
    let hi_radius = hi_circle * 0.5;
    let core_cx = core_l + 56.0;
    let core_cy = core_t + hi_radius;
    let tools_cx = tools_l + 56.0;
    let tools_cy = tools_t + hi_radius;

    let p0_x = tools_cx + hi_radius * 0.72;
    let p0_y = tools_cy - hi_radius * 0.69;
    let p2_x = core_cx - hi_radius * 0.72;
    let p2_y = core_cy + hi_radius * 0.69;
    let p1_x = (p0_x + p2_x) * 0.5 + 15.0 * zoom_scale;
    let p1_y = (p0_y + p2_y) * 0.5 + 13.0 * zoom_scale;

    let glow_steps = 28usize;
    let glow_size = 7.0;
    for i in 0..=glow_steps {
        let t = i as f32 / glow_steps as f32;
        let inv = 1.0 - t;
        let x = inv * inv * p0_x + 2.0 * inv * t * p1_x + t * t * p2_x;
        let y = inv * inv * p0_y + 2.0 * inv * t * p1_y + t * t * p2_y;
        graph_stage = graph_stage.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::tl(
                            y - glow_size * 0.5,
                            x - glow_size * 0.5,
                        ))
                        .w(glow_size)
                        .h(glow_size),
                )
                .with_background(tokens.spark.with_alpha(0.11))
                .with_radius(glow_size * 0.5),
        );
    }

    let arc_steps = 48usize;
    let dot_size = 2.5;
    for i in 0..=arc_steps {
        let t = i as f32 / arc_steps as f32;
        let inv = 1.0 - t;
        let x = inv * inv * p0_x + 2.0 * inv * t * p1_x + t * t * p2_x;
        let y = inv * inv * p0_y + 2.0 * inv * t * p1_y + t * t * p2_y;
        graph_stage = graph_stage.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::tl(
                            y - dot_size * 0.5,
                            x - dot_size * 0.5,
                        ))
                        .w(dot_size)
                        .h(dot_size),
                )
                .with_background(tokens.spark.with_alpha(0.95))
                .with_radius(dot_size * 0.5),
        );
    }

    graph_stage = graph_stage
        .child(impact_domain_node(
            core_t,
            core_l,
            "CORE",
            "1f",
            "Core Source",
            Some(("+11", "-3")),
            true,
            is_light,
            zoom_scale,
            tokens.spark,
            tokens,
        ))
        .child(impact_domain_node(
            tools_t,
            tools_l,
            "TOOLS",
            "1f",
            "Test Suite",
            Some(("+22", "-4")),
            true,
            is_light,
            zoom_scale,
            tokens.spark,
            tokens,
        ))
        .child(impact_domain_node(
            data_t,
            data_l,
            "DATA",
            "1f",
            "Data",
            None,
            false,
            is_light,
            zoom_scale,
            tokens.merged,
            tokens,
        ))
        .child(impact_domain_node(
            infra_t,
            infra_l,
            "INFRA",
            "4f",
            "Root Config",
            None,
            false,
            is_light,
            zoom_scale,
            tokens.success,
            tokens,
        ));

    let untouched_dot = if is_light {
        tokens.text_secondary
    } else {
        tokens.text_muted.with_alpha(0.7)
    };
    let legend_pill = Element::row(Role::Region)
        .with_label("Impact legend")
        .with_style(
            LayoutStyle::row()
                .px(12.0)
                .py(5.0)
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.85))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(legend_item("Added", tokens.success, tokens))
        .child(legend_item("Modified", tokens.spark, tokens))
        .child(legend_item("Deleted", tokens.danger, tokens))
        .child(legend_item("Untouched", untouched_dot, tokens));

    let zoom_out_target = (i32::from(zoom) - 15).clamp(50, 200);
    let zoom_in_target = (i32::from(zoom) + 15).clamp(50, 200);

    let zoom_out_btn = zoom_bar_button(
        "inspector-impact-zoom-out",
        "-",
        None,
        "Zoom out",
        UiAction::SetImpactZoom(zoom_out_target),
        hovered_test_id == Some("inspector-impact-zoom-out"),
        focused_test_id == Some("inspector-impact-zoom-out"),
        tokens,
    );
    let zoom_in_btn = zoom_bar_button(
        "inspector-impact-zoom-in",
        "+",
        None,
        "Zoom in",
        UiAction::SetImpactZoom(zoom_in_target),
        hovered_test_id == Some("inspector-impact-zoom-in"),
        focused_test_id == Some("inspector-impact-zoom-in"),
        tokens,
    );
    let zoom_fit_btn = zoom_bar_button(
        "inspector-impact-zoom-fit",
        "Fit",
        Some(IconKind::Grid),
        "Reset zoom to fit",
        UiAction::SetImpactZoom(105),
        hovered_test_id == Some("inspector-impact-zoom-fit"),
        focused_test_id == Some("inspector-impact-zoom-fit"),
        tokens,
    );
    let zoom_impact_btn = zoom_bar_button(
        "inspector-impact-zoom-reset",
        "Impact",
        Some(IconKind::CircleDot),
        "Center impact graph",
        UiAction::SetImpactZoom(105),
        hovered_test_id == Some("inspector-impact-zoom-reset"),
        focused_test_id == Some("inspector-impact-zoom-reset"),
        tokens,
    );

    let zoom_pill = Element::row(Role::Region)
        .with_label("Graph controls")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.9))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(999.0)
        .child(zoom_out_btn)
        .child(
            Element::text(
                format!("{zoom}%"),
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::Medium,
                    line_height: 1.2,
                    color: tokens.text_primary,
                    align: TextAlign::Center,
                    wrap: false,
                },
            )
            .with_test_id("inspector-impact-zoom-value"),
        )
        .child(zoom_in_btn)
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).h(12.0).shrink(0.0))
                .with_background(tokens.border_medium),
        )
        .child(zoom_fit_btn)
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).h(12.0).shrink(0.0))
                .with_background(tokens.border_medium),
        )
        .child(zoom_impact_btn);

    let bottom_left_controls = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(8.0, 2.0))
                .align(Align::Start)
                .gap(6.0),
        )
        .child(legend_pill)
        .child(zoom_pill);

    let canvas = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .child(
            Element::radial_glow(
                0.48,
                0.46,
                210.0,
                160.0,
                tokens.spark.with_alpha(0.055),
            )
            .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
        .child(graph_stage)
        .child(bottom_left_controls);

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .gap(10.0),
        )
        .child(banner)
        .child(canvas)
}

#[allow(clippy::too_many_arguments)]
fn zoom_bar_button(
    test_id: &str,
    text: &str,
    icon: Option<IconKind>,
    aria_label: &str,
    action: UiAction,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fg = if hovered {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(aria_label)
        .with_style(
            LayoutStyle::row()
                .h(20.0)
                .px(6.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some(icon_kind) = icon {
        btn = btn.child(Element::icon(icon_kind, fg, 10.0));
    }
    btn = btn.child(label(text, 10.5, FontWeight::Medium, fg));
    if hovered {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    if focused {
        btn = btn.with_border(Border::new(1.0, tokens.focus_ring));
    }
    btn
}

#[allow(clippy::too_many_arguments)]
fn impact_domain_node(
    top: f32,
    left: f32,
    layer: &str,
    files_tag: &str,
    name: &str,
    delta: Option<(&str, &str)>,
    highlighted: bool,
    is_light: bool,
    zoom_scale: f32,
    ring_color: Color,
    tokens: &ResolvedTokens,
) -> Element {
    let base_size = if highlighted { 64.0 } else { 54.0 };
    let circle_size = (base_size * zoom_scale).clamp(40.0, 88.0);
    let circle_bg = if highlighted {
        ring_color.with_alpha(if is_light { 0.22 } else { 0.18 })
    } else if is_light {
        ring_color.with_alpha(0.14)
    } else {
        ring_color.with_alpha(0.07)
    };
    let circle_border = if highlighted {
        Border::new(2.0, ring_color)
    } else if is_light {
        Border::new(1.5, ring_color.with_alpha(0.75))
    } else {
        Border::new(1.0, ring_color.with_alpha(0.26))
    };
    let layer_fg = if highlighted || is_light {
        ring_color
    } else {
        ring_color.with_alpha(0.55)
    };
    let files_fg = if highlighted || is_light {
        tokens.text_strong
    } else {
        tokens.text_muted.with_alpha(0.72)
    };

    let mut circle = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w(circle_size)
                .h(circle_size)
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(1.0)
                .shrink(0.0),
        )
        .with_background(circle_bg)
        .with_border(circle_border)
        .with_radius(circle_size * 0.5)
        .child(label(layer, 9.0, FontWeight::Bold, layer_fg))
        .child(label(files_tag, 10.5, FontWeight::SemiBold, files_fg));

    if highlighted {
        circle = circle.with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 18.0,
            spread: 1.0,
            color: ring_color.with_alpha(if is_light { 0.25 } else { 0.34 }),
        });
    }

    let name_el = if highlighted {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .px(8.0)
                    .py(2.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(6.0)
            .child(label(name, 11.0, FontWeight::SemiBold, tokens.text_strong))
    } else if is_light {
        label(name, 11.0, FontWeight::SemiBold, tokens.text_primary)
    } else {
        label(
            name,
            11.0,
            FontWeight::Medium,
            tokens.text_muted.with_alpha(0.78),
        )
    };

    let mut node = Element::column(Role::Region)
        .with_label(format!("{name} {layer} {files_tag}"))
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tl(top, left))
                .w(112.0)
                .align(Align::Center)
                .gap(5.0),
        )
        .child(circle)
        .child(name_el);

    if let Some((ins, dels)) = delta {
        let delta_pill = Element::row(Role::Badge)
            .with_label(format!("{ins} {dels}"))
            .with_style(
                LayoutStyle::row()
                    .px(7.0)
                    .py(1.5)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_sidebar)
            .with_border(Border::new(1.0, ring_color.with_alpha(0.45)))
            .with_radius(999.0)
            .child(Element::text(
                ins,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.2,
                    color: tokens.success,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ))
            .child(Element::text(
                dels,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.2,
                    color: tokens.danger,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ));
        node = node.child(delta_pill);
    }

    node
}

fn legend_item(text: &str, dot_color: Color, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(label(text, 10.5, FontWeight::Medium, tokens.text_muted))
}
