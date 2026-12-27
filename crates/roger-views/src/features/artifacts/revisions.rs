use super::editing::action;
use super::markdown;
use crate::features::widgets::{small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DocumentAction, Edges, FontKind, FontWeight, IconKind,
    Role, TextAlign, TextStyle, UiAction, UiCommand,
};
use roger_kit::{badge, label, popover, scroll_area, virtual_list, ButtonVariant, Tone};
use roger_layout::{Align, Element, ElementKind, LayoutStyle, Placement, Side};
use roger_protocol::{OrchArtifact, OrchArtifactRevision, OrchTask};
use roger_state::features::artifacts::documents::Comparison;
use roger_state::logic::plan::plan_diff::{
    PlanDiff, PlanDiffBlock, PlanSectionStatus,
};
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
    let border = if focused {
        tokens.focus_ring
    } else if active || hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let bg = if active || hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    Element::row(Role::Button)
        .with_test_id(TRIGGER)
        .with_label(format!("{ver} {who}"))
        .with_tooltip("View revision history, compare, or restore")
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
        .child(Element::icon(IconKind::Clock, tokens.text_secondary, 12.0))
        .child(label(
            "REVISION HISTORY",
            tokens.size_2xs,
            FontWeight::SemiBold,
            tokens.text_secondary,
        ))
        .child(roger_kit::spacer());
    if comparing.is_some() {
        head = head.child(small_button(
            ctx,
            "revisions-clear",
            "Clear diff",
            ButtonVariant::Ghost,
            None,
            compare(artifact, None),
        ));
    }
    let mut list = scroll_area(ctx.ui, "revisions-list", tokens);
    list.style.max_height = roger_layout::Dim::Px(360.0);
    list.style.padding = Edges::all(6.0);
    list.style.gap = 4.0;
    let revisions = ctx.state.features.artifacts.revisions.get(&artifact.id);
    match revisions.filter(|revisions| !revisions.is_empty()) {
        Some(revisions) => {
            list = list.children(
                revisions
                    .iter()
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
                line_height: 1.3,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(label(
            author(by_user),
            tokens.size_2xs,
            FontWeight::Medium,
            if by_user {
                tokens.success
            } else {
                tokens.accent_text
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
                .child(label(
                    "Current",
                    10.0,
                    FontWeight::Medium,
                    tokens.text_muted,
                )),
        );
    }
    head = head.child(roger_kit::spacer()).child(
        text_line(age, tokens.size_2xs, tokens.text_muted).with_tooltip(format_full_timestamp(
            &revision.created_at,
            ctx.state.utc_offset_minutes,
        )),
    );
    let mut row = Element::column(Role::ListItem)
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
        .with_background(if selected {
            tokens.accent_soft
        } else if current {
            tokens.bg_surface
        } else {
            Color::TRANSPARENT
        })
        .child(head);
    if let Some(summary) = revision.summary.as_deref().filter(|s| !s.is_empty()) {
        row = row.child(wrapped(summary, tokens.size_2xs, tokens.text_secondary));
    }
    if current {
        return row;
    }
    let text = if selected { "Comparing" } else { "Compare" };
    let restoring = ctx.state.features.artifacts.documents.restoring;
    row.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(4.0).align(Align::Center))
            .child(
                small_button(
                    ctx,
                    &format!("revision-{version}-compare"),
                    text,
                    ButtonVariant::Secondary,
                    None,
                    compare(artifact, Some(version)),
                )
                .with_tooltip(format!("Compare v{version} with v{}", artifact.version)),
            )
            .child(
                small_button(
                    ctx,
                    &format!("revision-{version}-restore"),
                    "Restore",
                    ButtonVariant::Ghost,
                    None,
                    action(DocumentAction::Restore {
                        artifact_id: artifact.id.clone(),
                        version,
                    }),
                )
                .with_tooltip(format!("Restore v{version} as a new revision"))
                .with_disabled(restoring),
            ),
    )
}

pub fn comparison(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let compared = ctx
        .state
        .features
        .artifacts
        .documents
        .comparison(&artifact.id)?;
    let bar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .px(12.0)
                .py(6.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .child(
            text_line(
                format!(
                    "Comparing v{} ({}) → v{}",
                    compared.version,
                    author(compared.by_user),
                    artifact.version
                ),
                tokens.size_sm,
                tokens.text_primary,
            )
            .with_test_id("compare-title"),
        )
        .child(roger_kit::spacer())
        .child(small_button(
            ctx,
            "compare-close",
            "Close compare",
            ButtonVariant::Secondary,
            None,
            compare(artifact, None),
        ));
    let body = match &compared.diff {
        Some(diff) => sections(ctx, task, artifact, diff),
        None => panes(ctx, artifact, compared),
    };
    Some(
        Element::column(Role::Region)
            .with_test_id("artifact-compare")
            .with_style(LayoutStyle::column().w_full().grow(1.0).min_h(0.0))
            .child(bar)
            .child(body),
    )
}

fn sections(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    diff: &PlanDiff,
) -> Element {
    let tokens = ctx.tokens;
    let mut list = scroll_area(ctx.ui, "compare-sections", tokens);
    list.style.flex_grow = 1.0;
    list.style.gap = 14.0;
    list.style.padding = Edges::xy(24.0, 16.0);
    for (index, section) in diff.sections.iter().enumerate() {
        let status = match section.status {
            PlanSectionStatus::Unchanged => None,
            PlanSectionStatus::Updated => Some(("Updated", Tone::Accent)),
            PlanSectionStatus::Added => Some(("Added", Tone::Success)),
            PlanSectionStatus::Removed => Some(("Removed", Tone::Danger)),
        };
        let mut head = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
            .child(label(
                section.heading.clone(),
                tokens.size_md,
                FontWeight::SemiBold,
                tokens.text_strong,
            ));
        if let Some((text, tone)) = status {
            head = head.child(badge(text, tone, tokens));
        }
        let blocks = section.blocks.iter().enumerate().map(|(at, block)| {
            let key = format!("artifact:{}:compare:{index}:{at}", artifact.id);
            match block {
                PlanDiffBlock::Unchanged(text) => markdown(ctx, task, key, text),
                PlanDiffBlock::Added(text) => {
                    changed(ctx, "Added", Tone::Success, markdown(ctx, task, key, text))
                }
                PlanDiffBlock::Removed(text) => {
                    changed(ctx, "Removed", Tone::Danger, markdown(ctx, task, key, text))
                }
                PlanDiffBlock::Modified {
                    old_text, new_text, ..
                } => {
                    let old = markdown(ctx, task, format!("{key}:old"), old_text);
                    let new = markdown(ctx, task, key, new_text);
                    Element::column(Role::Region)
                        .with_label("Modified")
                        .with_style(LayoutStyle::column().w_full().gap(4.0))
                        .child(changed(ctx, "Previous", Tone::Danger, old))
                        .child(changed(ctx, "Current", Tone::Success, new))
                }
            }
        });
        list = list.child(
            Element::column(Role::Region)
                .with_label(section.heading.clone())
                .with_style(LayoutStyle::column().w_full().shrink(0.0).gap(6.0))
                .child(head)
                .children(blocks),
        );
    }
    list
}

fn changed(ctx: &RenderCtx<'_>, name: &str, tone: Tone, content: Element) -> Element {
    let (background, border, _) = tone.colors(ctx.tokens);
    Element::column(Role::Region)
        .with_label(name)
        .with_style(LayoutStyle::column().w_full().padding(Edges::xy(8.0, 4.0)))
        .with_background(background)
        .with_border(Border::new(1.0, border))
        .with_radius(ctx.tokens.radius_sm)
        .child(content)
}

fn panes(ctx: &RenderCtx<'_>, artifact: &OrchArtifact, compared: &Comparison) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().grow(1.0).min_h(0.0).gap(1.0))
        .with_background(ctx.tokens.border_subtle)
        .child(pane(
            ctx,
            "compare-previous",
            format!("v{} · Previous", compared.version),
            &compared.previous_lines,
        ))
        .child(pane(
            ctx,
            "compare-current",
            format!("v{} · Current", artifact.version),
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
