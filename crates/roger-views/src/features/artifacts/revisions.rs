use super::editing::action;
use super::markdown;
use crate::features::widgets::{text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DocumentAction, Ease, Edges, FontKind, FontWeight,
    IconKind, RichText, Role, TextAlign, TextSpan, TextStyle, UiAction, UiCommand,
};
use roger_kit::{label, popover, scroll_area, virtual_list};
use roger_layout::{Align, Element, ElementKind, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{OrchArtifact, OrchArtifactRevision, OrchTask};
use roger_state::features::artifacts::documents::Comparison;
use roger_state::logic::plan::plan_diff::{PlanDiff, PlanSectionStatus};
use roger_state::logic::threads::age::{format_full_timestamp, format_relative_time};

const POPOVER: &str = "artifact-revisions";
const TRIGGER: &str = "artifact-history";

fn author(by_user: bool) -> &'static str {
    if by_user {
        "You"
    } else {
        "Agent"
    }
}

pub fn trigger(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let active = ctx.ui.popovers.is_open(POPOVER)
        || ctx
            .state
            .features
            .artifacts
            .documents
            .comparison(&artifact.id)
            .is_some();
    let hovered = ctx.is_hovered(TRIGGER);
    let focused = ctx.is_focused(TRIGGER);
    let dot_color = if artifact.edited_by_user {
        tokens.success
    } else {
        tokens.accent_color
    };
    let who = author(artifact.edited_by_user);
    let ver = format!("v{}", artifact.version.max(1));
    let border = if active || hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let bg = if active || hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let tip = if artifact.kind == "test_results" {
        "View revision history or compare"
    } else {
        "View revision history, compare, or restore"
    };
    Element::row(Role::Button)
        .with_test_id(TRIGGER)
        .with_label(format!("{ver} {who}"))
        .with_tooltip(tip)
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: POPOVER.into(),
            anchor: AnchorTo::Node(TRIGGER.into()),
        }))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(Element::text(
            ver,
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
        .child(label(
            who,
            tokens.size_2xs,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0))
}

pub fn history(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Option<Element> {
    let placement = Placement {
        side: Side::Bottom,
        align: Align::End,
        offset: 6.0,
    };
    popover(ctx.ui, POPOVER, placement, ctx.tokens, || {
        panel(ctx, artifact)
    })
}

fn panel(ctx: &RenderCtx<'_>, artifact: &OrchArtifact) -> Element {
    let tokens = ctx.tokens;
    let comparing = ctx
        .state
        .features
        .artifacts
        .documents
        .comparison(&artifact.id);
    let mut head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(11.0, 9.0))
                .gap(6.0)
                .align(Align::Center),
        )
        .child(Element::icon(IconKind::History, tokens.text_secondary, 12.0))
        .child(
            Element::text(
                "REVISION HISTORY",
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::SemiBold,
                    line_height: 1.45,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.04),
        )
        .child(roger_kit::spacer());
    if comparing.is_some() {
        let clear_id = "revisions-clear";
        let clear_hovered = ctx.is_hovered(clear_id);
        head = head.child(
            Element::row(Role::Button)
                .with_test_id(clear_id)
                .with_label("Clear diff")
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(6.0, 2.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(if clear_hovered {
                    tokens.accent_soft
                } else {
                    Color::TRANSPARENT
                })
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .with_action(compare(artifact, None))
                .with_focusable(true)
                .with_focused(ctx.is_focused(clear_id))
                .with_cursor(CursorKind::Pointer)
                .child(label(
                    "Clear diff",
                    tokens.size_2xs,
                    FontWeight::Medium,
                    tokens.accent_text,
                )),
        );
    }
    let mut list = scroll_area(ctx.ui, "revisions-list", tokens);
    list.style.max_height = roger_layout::Dim::Px(360.0);
    list.style.padding = Edges::all(7.0);
    list.style.gap = 4.0;
    let revisions = ctx.state.features.artifacts.revisions.get(&artifact.id);
    match revisions.filter(|revisions| !revisions.is_empty()) {
        Some(revisions) => {
            let mut sorted: Vec<&OrchArtifactRevision> = revisions.iter().collect();
            sorted.sort_by_key(|a| std::cmp::Reverse(a.version));
            list = list.children(
                sorted
                    .into_iter()
                    .map(|revision| row(ctx, artifact, revision, comparing)),
            );
        }
        None => {
            list = list.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().padding(Edges::xy(8.0, 10.0)))
                    .child(
                        text_line(
                            format!(
                                "v{} · {}",
                                artifact.version,
                                author(artifact.edited_by_user)
                            ),
                            tokens.size_xs,
                            tokens.text_muted,
                        )
                        .with_test_id("revisions-empty"),
                    ),
            );
        }
    }
    Element::column(Role::Dialog)
        .with_label("Artifact revisions")
        .with_style(LayoutStyle::column().w(280.0))
        .child(head)
        .child(roger_kit::divider(tokens))
        .child(list)
}

fn compare(artifact: &OrchArtifact, version: Option<i64>) -> UiAction {
    action(DocumentAction::Compare {
        artifact_id: artifact.id.clone(),
        version,
    })
}

fn row(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    revision: &OrchArtifactRevision,
    comparing: Option<&Comparison>,
) -> Element {
    let tokens = ctx.tokens;
    let version = revision.version;
    let current = version == artifact.version;
    let selected = comparing.is_some_and(|compare| compare.version == version);
    let age = format_relative_time(
        &revision.created_at,
        ctx.state.now_ms,
        ctx.state.utc_offset_minutes,
    );
    let by_user = revision.author == "user";
    let mut head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(Element::text(
            format!("v{version}"),
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_xs,
                weight: FontWeight::SemiBold,
                line_height: 1.45,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(Element::text(
            author(by_user),
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_2xs,
                weight: FontWeight::Medium,
                line_height: 1.45,
                color: if by_user {
                    tokens.success
                } else {
                    tokens.accent_text
                },
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    if current {
        head = head.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(5.0, 1.0))
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface_active)
                .with_radius(4.0)
                .child(Element::text(
                    "Current",
                    TextStyle {
                        font: FontKind::Sans,
                        size: 10.0,
                        weight: FontWeight::Medium,
                        line_height: 1.45,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    }
    head = head.child(roger_kit::spacer()).child(
        Element::text(
            age,
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_2xs,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        )
        .with_tooltip(format_full_timestamp(
            &revision.created_at,
            ctx.state.utc_offset_minutes,
        )),
    );
    let mut main = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(3.0))
        .child(head);
    if let Some(summary) = revision.summary.as_deref().filter(|s| !s.is_empty()) {
        main = main.child(roger_kit::paragraph(
            roger_state::logic::threads::status_ref_text::strip_status_refs(summary),
            tokens.size_2xs,
            tokens.text_secondary,
            1.4,
        ));
    }
    let row = Element::column(Role::ListItem)
        .with_test_id(format!("revision-{version}"))
        .with_label(format!("Revision v{version}"))
        .with_selected(selected)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(9.0, 8.0))
                .gap(6.0),
        )
        .with_radius(tokens.radius_sm)
        .with_border(Border::new(
            1.0,
            if current {
                tokens.border_subtle
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_background(if current {
            tokens.bg_surface
        } else {
            Color::TRANSPARENT
        })
        .child(main);
    if current {
        return row;
    }
    let text = if selected { "Comparing" } else { "Compare" };
    let restoring = ctx.state.features.artifacts.documents.restoring;
    let rev_act = |id: String,
                   label_text: &str,
                   icon: IconKind,
                   active: bool,
                   disabled: bool,
                   tip: String,
                   act: UiAction| {
        let hovered = !disabled && ctx.is_hovered(&id);
        let (bg, bdr, fg) = if active || hovered {
            (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
        } else {
            (tokens.bg_surface, tokens.border_subtle, tokens.text_primary)
        };
        let mut btn = Element::row(Role::Button)
            .with_test_id(id.clone())
            .with_label(label_text)
            .with_tooltip(tip)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(7.0, 3.0))
                    .gap(4.0)
                    .shrink(0.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, bdr))
            .with_radius(tokens.radius_sm)
            .with_action(act)
            .with_disabled(disabled)
            .with_focusable(true)
            .with_focused(ctx.is_focused(&id))
            .with_cursor(if disabled {
                CursorKind::Default
            } else {
                CursorKind::Pointer
            })
            .child(Element::icon(icon, fg, 11.0))
            .child(Element::text(
                label_text,
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: fg,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
        if disabled {
            btn = btn.with_effects(0.55, 0.0, 0.0);
        }
        btn
    };
    let mut actions = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(rev_act(
            format!("revision-{version}-compare"),
            text,
            IconKind::Columns2,
            selected,
            false,
            format!("Compare v{version} with v{}", artifact.version),
            compare(artifact, if selected { None } else { Some(version) }),
        ));
    if artifact.kind != "test_results" {
        actions = actions.child(rev_act(
            format!("revision-{version}-restore"),
            "Restore",
            IconKind::RotateCcw,
            false,
            restoring,
            format!("Restore v{version} as a new revision"),
            action(DocumentAction::Restore {
                artifact_id: artifact.id.clone(),
                version,
            }),
        ));
    }
    row.child(actions)
}

pub fn comparison_parts(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
) -> Option<(Element, Element)> {
    let tokens = ctx.tokens;
    let compared = ctx
        .state
        .features
        .artifacts
        .documents
        .comparison(&artifact.id)?;
    let base_style = TextStyle {
        font: FontKind::Sans,
        size: tokens.size_xs,
        weight: FontWeight::Regular,
        line_height: 1.35,
        color: tokens.text_secondary,
        align: TextAlign::Left,
        wrap: false,
    };
    let is_doc = ctx.state.is_document_artifact(artifact);
    let title = if is_doc {
        let mut bold_prev = TextSpan::new("earlier commit", &base_style);
        bold_prev.weight = FontWeight::SemiBold;
        bold_prev.color = tokens.text_strong;
        let mut bold_curr = TextSpan::new("Current", &base_style);
        bold_curr.weight = FontWeight::SemiBold;
        bold_curr.color = tokens.text_strong;
        let title_text = format!(
            "Comparing earlier commit ({}) → Current",
            author(compared.by_user),
        );
        Element::rich_text(RichText::new(
            &base_style,
            vec![
                TextSpan::new("Comparing ", &base_style),
                bold_prev,
                TextSpan::new(format!(" ({}) → ", author(compared.by_user)), &base_style),
                bold_curr,
            ],
        ))
        .with_test_id("compare-title")
        .with_label(title_text)
    } else {
        let mut bold_v1 = TextSpan::new(format!("v{}", compared.version), &base_style);
        bold_v1.weight = FontWeight::SemiBold;
        bold_v1.color = tokens.text_strong;
        let current_ver = artifact.version.max(1);
        let mut bold_v2 = TextSpan::new(format!("v{current_ver}"), &base_style);
        bold_v2.weight = FontWeight::SemiBold;
        bold_v2.color = tokens.text_strong;
        let title_text = format!(
            "Comparing v{} ({}) → v{current_ver}",
            compared.version,
            author(compared.by_user),
        );
        Element::rich_text(RichText::new(
            &base_style,
            vec![
                TextSpan::new("Comparing ", &base_style),
                bold_v1,
                TextSpan::new(format!(" ({}) → ", author(compared.by_user)), &base_style),
                bold_v2,
            ],
        ))
        .with_test_id("compare-title")
        .with_label(title_text)
    };
    let close_id = "compare-close";
    let close_hovered = ctx.is_hovered(close_id);
    let close_btn = Element::row(Role::Button)
        .with_test_id(close_id)
        .with_label("Close compare")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if close_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .with_action(compare(artifact, None))
        .with_focusable(true)
        .with_focused(ctx.is_focused(close_id))
        .with_cursor(CursorKind::Pointer)
        .child(label(
            "Close compare",
            tokens.size_xs,
            FontWeight::Medium,
            tokens.text_primary,
        ));
    let bar = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .padding(Edges::xy(14.0, 6.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_elevated)
                .child(title)
                .child(roger_kit::spacer())
                .child(close_btn),
        )
        .child(roger_kit::divider(tokens));
    let body = match &compared.diff {
        Some(diff) => sections(ctx, task, artifact, compared.version, diff),
        None => panes(ctx, artifact, compared),
    };
    let body_wrap = Element::column(Role::Region)
        .with_test_id("artifact-compare")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0),
        )
        .child(body);
    Some((bar, body_wrap))
}

fn compare_tag(text: &str, ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 1.0))
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface_hover)
        .with_radius(tokens.radius_sm)
        .child(label(
            text,
            tokens.size_2xs,
            FontWeight::Medium,
            tokens.text_muted,
        ))
}

fn sections(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    prev_version: i64,
    diff: &PlanDiff,
) -> Element {
    let tokens = ctx.tokens;
    let is_doc = ctx.state.is_document_artifact(artifact);
    let curr_version = artifact.version.max(1);
    let mut list = scroll_area(ctx.ui, "compare-sections", tokens);
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::xy(28.0, 22.0);
    let changed_count = diff.summary.changed_sections();
    let changed_word = if changed_count == 1 {
        "section"
    } else {
        "sections"
    };
    let range_label = if is_doc {
        "Earlier commit → Current".to_string()
    } else {
        format!("v{prev_version} → v{curr_version}")
    };
    let mut strip = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(0.0, 0.0, 10.0, 0.0))
                .gap(7.0)
                .align(Align::Center),
        )
        .child(Element::text(
            range_label,
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_xs,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.text_secondary,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    if changed_count > 0 {
        strip = strip
            .child(text_line("·", tokens.size_xs, tokens.text_muted))
            .child(text_line(
                format!("{changed_count} {changed_word} changed"),
                tokens.size_xs,
                tokens.text_muted,
            ));
    }
    let prev_head_label = if is_doc {
        "Earlier commit".to_string()
    } else {
        format!("v{prev_version} · Previous")
    };
    let curr_head_label = if is_doc {
        "Current".to_string()
    } else {
        format!("v{curr_version} · Current")
    };
    let col_heads = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).align(Align::Stretch))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(0.0)
                        .grow(1.0)
                        .padding(Edges::new(9.0, 20.0, 9.0, 0.0))
                        .align(Align::Center),
                )
                .child(Element::text(
                    prev_head_label,
                    TextStyle {
                        font: FontKind::Mono,
                        size: tokens.size_xs,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        )
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                .with_background(tokens.border_subtle),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(0.0)
                        .grow(1.0)
                        .padding(Edges::new(9.0, 0.0, 9.0, 20.0))
                        .align(Align::Center),
                )
                .child(Element::text(
                    curr_head_label,
                    TextStyle {
                        font: FontKind::Mono,
                        size: tokens.size_xs,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    let mut grid = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(strip)
        .child(roger_kit::divider(tokens))
        .child(col_heads)
        .child(roger_kit::divider(tokens));
    let visible: Vec<_> = if changed_count > 0 {
        diff.sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.status != PlanSectionStatus::Unchanged)
            .collect()
    } else {
        diff.sections.iter().enumerate().collect()
    };
    for (row_idx, (index, section)) in visible.into_iter().enumerate() {
        if row_idx > 0 {
            grid = grid.child(roger_kit::divider(tokens));
        }
        let mut prev_cell = Element::column(Role::Region).with_style(
            LayoutStyle::column()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::new(16.0, 20.0, 16.0, 0.0))
                .gap(9.0),
        );
        if section.status == PlanSectionStatus::Added {
            let empty_style = TextStyle {
                font: FontKind::Sans,
                size: tokens.size_xs,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: true,
            };
            let mut span = TextSpan::new(
                if is_doc {
                    "Not in earlier commit".to_string()
                } else {
                    format!("Not in v{prev_version}")
                },
                &empty_style,
            );
            span.italic = true;
            prev_cell = prev_cell.child(Element::rich_text(RichText::new(
                &empty_style,
                vec![span],
            )));
        } else {
            let prev_heading = section
                .previous_heading
                .as_deref()
                .unwrap_or(&section.heading);
            let mut prev_head = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Center),
                )
                .child(
                    label(
                        prev_heading,
                        tokens.size_md,
                        FontWeight::SemiBold,
                        tokens.text_secondary,
                    )
                    .ellipsis(),
                );
            if section.status == PlanSectionStatus::Removed {
                prev_head = prev_head.child(compare_tag("Removed", ctx));
            }
            prev_cell = prev_cell.child(prev_head);
            if let Some(prev_body) = section
                .previous_body
                .as_deref()
                .filter(|b| !b.trim().is_empty())
            {
                let key = format!("artifact:{}:compare-prev:{index}", artifact.id);
                prev_cell = prev_cell.child(markdown(ctx, task, key, prev_body));
            }
        }
        let prev_id = format!("compare-prev:{}:{index}", artifact.id);
        let prev_hovered = ctx.is_hovered(&prev_id);
        let prev_target = if prev_hovered { 0.96 } else { 0.78 };
        let prev_op = ctx.ui.motion.value(&prev_id, prev_target);
        prev_cell = prev_cell
            .with_test_id(prev_id.clone())
            .with_motion(prev_id, prev_target, prev_target, 100, Ease::Out)
            .with_effects(prev_op, 0.0, 0.0);

        let mut curr_cell = Element::column(Role::Region).with_style(
            LayoutStyle::column()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::new(16.0, 0.0, 16.0, 20.0))
                .gap(9.0),
        );
        if section.status == PlanSectionStatus::Removed {
            let empty_style = TextStyle {
                font: FontKind::Sans,
                size: tokens.size_xs,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: true,
            };
            let mut span = TextSpan::new(
                if is_doc {
                    "Removed in current".to_string()
                } else {
                    format!("Removed in v{curr_version}")
                },
                &empty_style,
            );
            span.italic = true;
            curr_cell = curr_cell.child(Element::rich_text(RichText::new(
                &empty_style,
                vec![span],
            )));
        } else {
            let mut curr_head = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Center),
                )
                .child(
                    label(
                        section.heading.clone(),
                        tokens.size_md,
                        FontWeight::SemiBold,
                        tokens.text_strong,
                    )
                    .ellipsis(),
                );
            match section.status {
                PlanSectionStatus::Updated => {
                    curr_head = curr_head.child(compare_tag("Updated", ctx));
                }
                PlanSectionStatus::Added => {
                    curr_head = curr_head.child(compare_tag("New", ctx));
                }
                _ => {}
            }
            curr_cell = curr_cell.child(curr_head);
            if !section.body.trim().is_empty() {
                let key = format!("artifact:{}:compare-curr:{index}", artifact.id);
                curr_cell = curr_cell.child(markdown(ctx, task, key, &section.body));
            }
        }

        let row = Element::row(Role::Region)
            .with_label(section.heading.clone())
            .with_style(LayoutStyle::row().w_full().shrink(0.0).align(Align::Stretch))
            .child(prev_cell)
            .child(
                Element::container(Role::Separator)
                    .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
                    .with_background(tokens.border_subtle),
            )
            .child(curr_cell);
        grid = grid.child(row);
    }
    list.child(grid)
}

fn panes(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, compared: &Comparison) -> Element {
    let is_doc = ctx.state.is_document_artifact(artifact);
    let prev_title = if is_doc {
        "Earlier commit".to_string()
    } else {
        format!("v{} · Previous", compared.version)
    };
    let curr_title = if is_doc {
        "Current".to_string()
    } else {
        format!("v{} · Current", artifact.version)
    };
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().grow(1.0).min_h(0.0).gap(1.0))
        .with_background(ctx.tokens.border_subtle)
        .child(pane(
            ctx,
            "compare-previous",
            prev_title,
            &compared.previous_lines,
        ))
        .child(pane(
            ctx,
            "compare-current",
            curr_title,
            &compared.current_lines,
        ))
}

fn pane(ctx: &RenderCtx<'_>, id: &str, title: String, lines: &[String]) -> Element {
    let tokens = ctx.tokens;
    let mut list = virtual_list(ctx.ui, id, lines.len(), 18.0, tokens, |index| {
        let mut line = wrapped(lines[index].clone(), tokens.size_sm, tokens.text_primary);
        if let ElementKind::Text { style, .. } = &mut line.kind {
            style.font = FontKind::Mono;
        }
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0).min_h(18.0))
            .child(line)
    });
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::all(12.0);
    Element::column(Role::Region)
        .with_label(title.clone())
        .with_test_id(format!("{id}-pane"))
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
        .child(list)
}
