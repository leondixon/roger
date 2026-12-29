use crate::features::widgets::{icon_button, small_button, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Ease, Edges, FontWeight, IconKind, ResolvedTokens, Role, Shadow,
    UiAction,
};
use roger_kit::{badge, divider, label, scroll_area, spacer, ButtonVariant, Tone};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{ProjectCommand, ProjectRepoIndex};
use roger_state::logic::threads::age::format_relative_time;
use roger_state::AppState;

fn is_hovered(hovered_test_id: Option<&str>, test_id: &str) -> bool {
    hovered_test_id == Some(test_id)
}

fn pop_shadow(tokens: &ResolvedTokens) -> Shadow {
    Shadow {
        offset_x: 0.0,
        offset_y: 10.0,
        blur: 28.0,
        spread: 0.0,
        color: tokens.shadow_pop,
    }
}

fn dot(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let s = hex.trim().strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color::from_rgba8(r, g, b, 0xff))
}

/// Shared cross-repo handoff menu: choose a repository to start a linked Plan thread.
pub fn build_action_in_repo_popover(
    ctx: &RenderCtx<'_>,
    source_task_id: &str,
    inset: AbsoluteInset,
    justify: Justify,
) -> Element {
    let (state, tokens, hovered_test_id) = (ctx.state, ctx.tokens, ctx.hovered_test_id);
    let projects = state.available_target_projects();
    let palette: [Color; 5] = [
        Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
        Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
        Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
        Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
        Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
    ];

    let mut popover = Element::column(Role::Dialog)
        .with_test_id("action-in-repo-popover")
        .with_label("Choose target repository")
        .with_style(
            LayoutStyle::column()
                .w(212.0)
                .padding(Edges::all(5.0))
                .gap(2.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(8.0)
        .with_shadow(pop_shadow(tokens))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(9.0).py(4.0))
                .child(label(
                    "ACTION IN REPO",
                    9.5,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                )),
        );

    for (idx, (pid, name, color_opt)) in projects.into_iter().enumerate() {
        let tid = format!("action-in-repo-opt-{pid}");
        let hovered = is_hovered(hovered_test_id, &tid);
        let dot_color = color_opt
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(palette[idx % palette.len()]);
        let mut row = Element::row(Role::Button)
            .with_test_id(tid)
            .with_label(name.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .h(28.0)
                    .px(9.0)
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0)
                    .clip(),
            )
            .with_radius(6.0)
            .with_action(UiAction::ActionTaskInRepo {
                source_task_id: source_task_id.to_string(),
                project_id: pid,
            })
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(dot(dot_color, 7.0))
            .child(label(name, 11.5, FontWeight::Regular, tokens.text_primary).ellipsis());
        if hovered {
            row = row.with_background(tokens.bg_selected);
        }
        popover = popover.child(row);
    }

    let shown = ctx.ui.motion.value("popover:action-in-repo", 0.0);
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(inset)
                .justify(justify)
                .align(Align::Start),
        )
        .with_motion("popover:action-in-repo", 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (shown - 1.0) * 2.0)
        .child(popover)
}

pub fn build_indexed_repos_popover(ctx: &RenderCtx<'_>) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let repos = listed_repos(state);

    let mut title = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .min_h(24.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .child(
            label(
                "Internal Repo Context",
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
        .child(spacer());
    if !state.repo_indexes.is_empty() {
        let indexing = state.is_loading(ProjectCommand::ReindexAll {})
            || state.is_loading(ProjectCommand::RepoIndexes {});
        title = title.child(
            small_button(
                ctx,
                "indexed-reindex-all",
                "Re-index all",
                ButtonVariant::Ghost,
                Some(IconKind::Refresh),
                UiAction::Run(Box::new(ProjectCommand::ReindexAll {}.into())),
            )
            .with_disabled(indexing),
        );
    }
    let header = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().px(8.0).py(4.0).gap(2.0))
        .child(title)
        .child(wrapped(
            "Cached domain boundaries & architecture summaries",
            10.0,
            tokens.text_muted,
        ));

    let mut list = Element::column(Role::List)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(2.0));

    let whole_active = state.orbit_focused_planet.is_none();
    let whole_hovered = ctx.is_hovered("indexed-repo-all");
    let mut whole_row = Element::row(Role::Button)
        .with_test_id("indexed-repo-all")
        .with_label("Whole system")
        .with_selected(whole_active)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(28.0)
                .shrink(0.0)
                .px(8.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_radius(6.0)
        .with_action(UiAction::FocusOrbitPlanet(None))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(dot(tokens.accent_text, 6.0))
        .child(label(
            "Whole system",
            11.5,
            if whole_active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            if whole_active {
                tokens.accent_text
            } else {
                tokens.text_primary
            },
        ))
        .child(spacer());
    if whole_active {
        whole_row = whole_row
            .with_background(tokens.accent_soft)
            .child(Element::icon(IconKind::Check, tokens.accent_text, 11.0));
    } else if whole_hovered {
        whole_row = whole_row.with_background(tokens.bg_surface_hover);
    }
    list = list.child(whole_row);

    if repos.is_empty() {
        list = list.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(8.0).py(8.0))
                .child(wrapped(
                    "No indexed repositories yet. Add a project from the launcher to build its domain map automatically.",
                    11.0,
                    tokens.text_muted,
                )),
        );
    }

    for (index, repo) in repos.iter().enumerate() {
        list = list.child(repo_row(ctx, index, repo));
    }

    let mut scroller = scroll_area(ctx.ui, "indexed-repos-list", tokens).child(list);
    scroller.style = scroller.style.w_full().max_h(360.0);

    let shown = ctx.ui.motion.value("popover:orbit-repos", 0.0);
    Element::column(Role::Dialog)
        .with_test_id("orbit-repos-popover")
        .with_label("Indexed repositories")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tr(46.0, 16.0))
                .w(320.0)
                .padding(Edges::all(8.0))
                .gap(4.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(10.0)
        .with_shadow(pop_shadow(tokens))
        .with_motion("popover:orbit-repos", 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (shown - 1.0) * 2.0)
        .child(header)
        .child(divider(tokens))
        .child(scroller)
}

const ORBIT_PLANETS: usize = 5;

struct ListedRepo<'a> {
    name: String,
    color: Color,
    planet_idx: Option<usize>,
    index: Option<&'a ProjectRepoIndex>,
    demo_detail: &'static str,
}

fn listed_repos(state: &AppState) -> Vec<ListedRepo<'_>> {
    let planet_colors: [Color; ORBIT_PLANETS] = [
        Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff),
        Color::from_rgba8(0x63, 0x66, 0xf1, 0xff),
        Color::from_rgba8(0x38, 0xbd, 0xf8, 0xff),
        Color::from_rgba8(0x34, 0xd3, 0x99, 0xff),
        Color::from_rgba8(0xf5, 0x9e, 0x0b, 0xff),
    ];
    let world = state.orbit_world();
    if !state.projects.is_empty() {
        let mut projects: Vec<_> = state.projects.iter().collect();
        projects.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        return projects
            .into_iter()
            .enumerate()
            .map(|(at, project)| ListedRepo {
                name: project.name.clone(),
                color: parse_hex_color(&project.color)
                    .unwrap_or(planet_colors[at % ORBIT_PLANETS]),
                planet_idx: world.planets.iter().position(|p| p.id == project.id),
                index: state
                    .repo_index_for_project(Some(&project.id))
                    .or_else(|| state.repo_index_for_project(Some(&project.name))),
                demo_detail: "Not indexed",
            })
            .collect();
    }
    if !state.connection.is_demo() {
        return Vec::new();
    }
    let domains = [
        "5 domains",
        "4 domains",
        "3 domains",
        "3 domains",
        "2 domains",
    ];
    roger_core::orbit::PLANET_NAMES
        .iter()
        .enumerate()
        .map(|(at, name)| ListedRepo {
            name: (*name).to_string(),
            color: planet_colors[at % ORBIT_PLANETS],
            planet_idx: (at < world.planets.len()).then_some(at),
            index: None,
            demo_detail: domains[at % domains.len()],
        })
        .collect()
}

fn index_detail(state: &AppState, index: &ProjectRepoIndex) -> String {
    if state.is_loading(ProjectCommand::Refine {
        project_id: index.project_id.clone(),
    }) {
        return "Refining with AI…".to_string();
    }
    if state.is_loading(ProjectCommand::Reindex {
        project_id: index.project_id.clone(),
    }) {
        return "Re-indexing…".to_string();
    }
    let apps = if index.is_monorepo && index.apps.len() > 1 {
        format!("{} apps · ", index.apps.len())
    } else {
        String::new()
    };
    let age = format_relative_time(&index.indexed_at, state.now_ms, state.utc_offset_minutes);
    let age = if age.is_empty() {
        "just now"
    } else {
        &age
    };
    format!(
        "{apps}{} domains · {} files · {age}",
        index.domains.len(),
        index.total_files
    )
}

fn repo_row(ctx: &RenderCtx<'_>, at: usize, repo: &ListedRepo<'_>) -> Element {
    let (state, tokens) = (ctx.state, ctx.tokens);
    let test_id = format!("indexed-repo-{at}");
    let planet = repo.planet_idx;
    let active = planet.is_some() && state.orbit_focused_planet == planet;
    let detail = repo.index.map_or_else(
        || repo.demo_detail.to_string(),
        |index| index_detail(state, index),
    );

    let mut heading = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .child(
            label(
                repo.name.as_str(),
                11.5,
                if active {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                if active {
                    tokens.accent_text
                } else {
                    tokens.text_primary
                },
            )
            .ellipsis(),
        );
    if let Some(index) = repo.index {
        if !index.structural_hash.is_empty() {
            heading = heading.child(
                label(
                    format!("#{}", index.structural_hash),
                    9.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                )
                .with_style(LayoutStyle::default().shrink(0.0)),
            );
        }
        let source = match index.source.as_str() {
            "config" => Some(".roger"),
            "ai_refined" => Some("AI"),
            _ => None,
        };
        if let Some(source) = source {
            heading = heading.child(badge(source, Tone::Muted, tokens));
        }
    }
    let words = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0),
        )
        .child(heading)
        .child(
            label(
                detail.clone(),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );

    let role = if planet.is_some() { Role::Button } else { Role::Region };
    let mut focus = Element::row(role)
        .with_test_id(test_id.clone())
        .with_label(repo.name.clone())
        .with_value(detail)
        .with_selected(active)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .px(8.0)
                .py(5.0)
                .gap(8.0)
                .align(Align::Center)
                .clip(),
        )
        .with_radius(6.0)
        .child(dot(repo.color, 6.0))
        .child(words);
    if let Some(idx) = planet {
        focus = focus
            .with_action(UiAction::FocusOrbitPlanet(Some(idx)))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer);
    }
    if active {
        focus = focus.with_background(tokens.accent_soft);
    } else if planet.is_some() && ctx.is_hovered(&test_id) {
        focus = focus.with_background(tokens.bg_surface_hover);
    }

    let mut row = Element::row(Role::ListItem)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .gap(2.0)
                .align(Align::Center),
        )
        .child(focus);
    if let Some(index) = repo.index {
        let project_id = index.project_id.clone();
        let busy = state.is_loading(ProjectCommand::Refine {
            project_id: project_id.clone(),
        }) || state.is_loading(ProjectCommand::Reindex {
            project_id: project_id.clone(),
        });
        let refine = ProjectCommand::Refine {
            project_id: project_id.clone(),
        };
        let reindex = ProjectCommand::Reindex {
            project_id: project_id.clone(),
        };
        row = row
            .child(
                icon_button(
                    ctx,
                    &format!("indexed-refine-{project_id}"),
                    &format!("AI refine {}", repo.name),
                    IconKind::Sparkle,
                    UiAction::Run(Box::new(refine.into())),
                )
                .with_tooltip("Refine domain labels, layers & summaries with AI")
                .with_disabled(busy),
            )
            .child(
                icon_button(
                    ctx,
                    &format!("indexed-reindex-{project_id}"),
                    &format!("Re-index {}", repo.name),
                    IconKind::Refresh,
                    UiAction::Run(Box::new(reindex.into())),
                )
                .with_tooltip("Re-scan repository structure and git ownership")
                .with_disabled(busy),
            );
    }
    row
}
