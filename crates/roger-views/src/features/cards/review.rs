mod checks;
mod decide;
mod run;

use super::controls::{thread_controls, Notice};
use super::live::status_line;
use super::progress::progress;
use super::steps::steps;
use crate::features::cards::artifacts::{build_artifact_stage, ArtifactStage, DiffPills};
use super::head::compact_head;
use crate::features::cards::{flat_composer, measure_head_text, model_flag, wrap_head_items, HeadItem};
use crate::features::composer::Composer;
use crate::features::status_chips::{relations_strip, status_chip, status_linked_text, status_marks};
use crate::main_view::RenderCtx;
use decide::{close_confirm, footer, recovery};
use roger_core::{
    AnchorTo, ArtifactStageAction, BlockBreak, Border, CardsAction, Color, CursorKind,
    DocumentsAction, Edges, FontKind, FontWeight, HoldAction, IconKind, InspectorAction,
    InspectorTab, MdEvent, PaintCommand, Point, ReviewAction, Role, Selectable, SpanChip, Stroke,
    TextAlign, TextSpan, TextStyle, UiAction, UiCommand, VectorPath,
};
use roger_kit::rich::reference_hover;
use roger_kit::{
    badge, button, button_with_kbd, divider, hstack, label, menu, mode_toggle, paragraph,
    rich::MarkdownView, scroll_area, scroll_scope, split_wrapping_row, wrapping_row, ButtonVariant,
    MenuItem, Tone,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle, Placement};
use roger_protocol::{OrchSuggestedAction, OrchTask, OrchTaskStatus};
use roger_state::features::review::{
    review_draft, review_field, ReviewBusy, ReviewCard, ReviewFacts,
};
use roger_state::logic::integrations::linear_issue_links::split_status_refs;
use roger_state::logic::threads::status_ref_text::is_thread_ref;
use roger_state::logic::review::followup::{
    read_only_primary_action, CardBusy, PrimaryAction, ReadOnlyCard, SuggestedActionKind,
};
use roger_state::logic::review::outcome::{OutcomeBlock, OutcomeTextRun};
use roger_state::logic::threads::assignments::{
    assigned_issue_key, internal_ticket_id, is_auto_fix_task,
};
use roger_state::logic::threads::merge_recovery::describe_merge_blocker;
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::threads_hud::{describe_task_loop_badge, LoopBadgeTone};
use roger_state::DeckCard;

const MAX_DOMAIN_PILLS: usize = 5;
const PAD_X: f32 = 22.0;

struct Card<'a, 'c> {
    ctx: &'a RenderCtx<'c>,
    task: &'a OrchTask,
    facts: ReviewFacts,
    state: Option<&'a ReviewCard>,
    busy: bool,
    outcome_pending: bool,
    deck: &'a DeckCard,
}

impl Card<'_, '_> {
    fn button(
        &self,
        id: &str,
        text: impl Into<String>,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        action: impl Into<UiAction>,
    ) -> Element {
        let ctx = self.ctx;
        button(
            id,
            text,
            variant,
            icon,
            action.into(),
            ctx.is_hovered(id),
            ctx.is_focused(id),
            ctx.tokens,
        )
    }

    fn id(&self) -> String {
        self.task.id.clone()
    }

    fn open(&self, task_id: &str, tab: InspectorTab) -> UiAction {
        UiAction::OpenInspector {
            task_id: task_id.to_string(),
            tab,
        }
    }

    fn read_only_primary(&self) -> PrimaryAction {
        let state = self.ctx.state;
        read_only_primary_action(ReadOnlyCard {
            selected_actions: &state.selected_actions(self.task),
            has_input: state.review_has_input(&self.task.id),
            has_suggested_actions: !self.task.suggested_actions.is_empty(),
            has_findings: !self.task.latest_summary.trim().is_empty() || self.artifact_count() > 0,
            busy: match state.review_busy(&self.task.id) {
                None => CardBusy::Idle,
                Some(ReviewBusy::Spawn) => CardBusy::Spawning,
                Some(_) => CardBusy::Other,
            },
            mod_key: "⌘",
        })
    }

    fn artifact_count(&self) -> usize {
        let artifacts = &self.ctx.state.artifacts;
        artifacts
            .iter()
            .filter(|a| a.task_id == self.task.id)
            .count()
    }

    fn has_conflicts(&self) -> bool {
        self.task.merge_blocker.as_ref().is_some_and(|blocker| {
            describe_merge_blocker(blocker, &self.facts.base_branch).can_resolve_conflicts
        })
    }

    fn held_by_tests(&self) -> bool {
        self.task.merge_blocker.as_ref().is_some_and(|blocker| {
            describe_merge_blocker(blocker, &self.facts.base_branch).can_merge_anyway
        })
    }
}

fn disabled(element: Element, off: bool) -> Element {
    if off {
        element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
    } else {
        element
    }
}

fn section() -> Element {
    Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w_full()
            .gap(7.0)
            .shrink(0.0),
    )
}

fn line() -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
}

fn dot(color: Color) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().w(6.0).h(6.0).shrink(0.0))
        .with_background(color)
        .with_radius(3.0)
}

pub fn build_review_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let Some(task) = ctx.state.task_by_id(&deck.task_id) else {
        return base;
    };
    let card = Card {
        ctx,
        task,
        facts: ctx.state.review_facts(task),
        state: ctx.state.review_card(&task.id),
        busy: ctx.state.review_busy(&task.id).is_some(),
        outcome_pending: ctx.state.review_outcome_pending(task),
        deck,
    };

    let (test_artifacts, other_artifacts) = card.partitioned_artifacts();
    let checks_strip = checks::checks_strip(ctx, card.task, &test_artifacts, card.outcome_pending);
    let has_check_pills = checks_strip.is_some();

    let mut body = scroll_scope(
        scroll_area(ctx.ui, "review-body", ctx.tokens),
        ctx.ui,
        deck.id.as_str(),
    )
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, PAD_X, 20.0, PAD_X))
                .gap(16.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(crate::features::cards::catch_up_block(ctx, deck))
        .child(card.copy(has_check_pills));
    body = body.children(checks_strip);
    body = body.children(card.work(other_artifacts));
    body = body
        .children(thread_controls(ctx, task, |notice| match notice {
            Notice::Ready => task.merge_blocker.is_none(),
            Notice::Resumed => true,
            _ => false,
        }))
        .children(progress(ctx, task))
        .child(steps(ctx, task));
    body = body.children(card.suggestions());
    body = body.children(card.warning());
    body = body.children(card.target_repo());
    if !card.facts.push_failed {
        body = body.child(card.composer());
    }
    body = body.child(card.status_line());

    base.child(card.head((active_idx, total)))
        .children(relations_strip(ctx, card.task, false))
        .child(divider(ctx.tokens))
        .child(body)
        .children(recovery(&card))
        .children(close_confirm(&card))
        .child(footer(&card))
}

impl<'a, 'c> Card<'a, 'c> {
    fn partitioned_artifacts(&self) -> (Vec<&'c roger_protocol::OrchArtifact>, Vec<&'c roger_protocol::OrchArtifact>) {
        let state = self.ctx.state;
        let shown = state.card_artifacts(&self.task.id, None);
        let mut tests = Vec::new();
        let mut others = Vec::new();
        for artifact in shown
            .into_iter()
            .flat_map(|shown| &shown.ids)
            .filter_map(|id| state.artifact_by_id(id))
        {
            if artifact.kind == "test_results" {
                tests.push(artifact);
            } else {
                others.push(artifact);
            }
        }
        (tests, others)
    }

    fn work(&self, artifacts: Vec<&'c roger_protocol::OrchArtifact>) -> Vec<Element> {
        let ctx = self.ctx;
        let (state, id) = (ctx.state, self.task.id.as_str());
        let shown = state.card_artifacts(id, None);
        let explainer = state.features.cards.explainers_by_task.get(id);
        let waiting = explainer.is_some_and(|status| status.status != "ready");
        let can_generate = self.facts.read_only && !waiting;
        let facts = &self.facts;
        let diff = facts.shows_diff_pills()
            .then(|| DiffPills {
                task_id: id,
                stats: facts.diff_stats,
                guide_count: state.review_guide_count(id),
            });
        let has_other_pills =
            !artifacts.is_empty() || explainer.is_some() && waiting || can_generate || diff.is_some();

        let mut leading = None;
        let mut menu = None;
        if has_other_pills {
            if let Some((pill, list)) = self.leading_run_pill() {
                leading = Some(pill);
                menu = list;
            }
        }
        let stage = build_artifact_stage(
            ctx,
            ArtifactStage {
                leading,
                artifacts,
                explainer,
                explain: Some(ArtifactStageAction::GenerateExplainer(self.id()).into()),
                can_generate,
                diff,
                hidden: shown.map_or(0, |shown| shown.hidden),
                open_all: shown
                    .and_then(|shown| shown.latest.clone())
                    .map(|latest| InspectorAction::OpenAllArtifacts(latest).into()),
            },
        );
        let mut rows = Vec::new();
        if let Some(stage) = stage {
            rows.push(section().child(stage).children(menu));
        }
        rows.extend(self.run_section(has_other_pills));
        rows
    }

    fn head(&self, (index, total): (usize, usize)) -> Element {
        let ctx = self.ctx;
        let (tokens, task, facts) = (ctx.tokens, self.task, &self.facts);
        let meta = |text: String| {
            Element::text(
                text,
                super::head::head_text_style(FontKind::Sans, FontWeight::Regular, tokens.text_muted),
            )
        };
        let (kind, color) = if facts.push_failed {
            ("Push failed", tokens.warning)
        } else if facts.read_only {
            let kind = if facts.audit { "Audit" } else { "Research" };
            (kind, tokens.warning)
        } else {
            ("Review", tokens.accent_text)
        };
        let kind_font = FontKind::Sans.tracked(11.0 * 0.02);
        let mut items = vec![HeadItem::without_sep(
            hstack(6.0)
                .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                .child(dot(color))
                .child(
                    Element::text(
                        kind,
                        super::head::head_text_style(FontKind::Sans, FontWeight::SemiBold, color),
                    )
                    .with_letter_spacing_em(0.02)
                    .with_test_id("review-kind"),
                ),
            12.0 + measure_head_text(kind, kind_font, 11.0, FontWeight::SemiBold),
        )];
        if facts.read_only && !facts.push_failed {
            items.push(HeadItem::new(
                meta("Read-only".to_string()).with_style(LayoutStyle::default().shrink(0.0)),
                measure_head_text(
                    "Read-only",
                    FontKind::Sans.normal(),
                    11.0,
                    FontWeight::Regular,
                ),
            ));
        }
        if is_auto_fix_task(task) {
            items.push(HeadItem::without_sep(
                badge("Auto-fix", Tone::Accent, tokens),
                measure_head_text("Auto-fix", FontKind::Sans, 10.5, FontWeight::Medium) + 14.0,
            ));
        }
        if let Some(loop_badge) = describe_task_loop_badge(task)
            .filter(|badge| badge.active || !self.outcome_pending)
        {
            let tone = match loop_badge.tone {
                LoopBadgeTone::Accent => Tone::Accent,
                LoopBadgeTone::Success => Tone::Success,
                LoopBadgeTone::Warning => Tone::Warning,
                LoopBadgeTone::Danger => Tone::Danger,
                LoopBadgeTone::Neutral => Tone::Neutral,
            };
            let width =
                measure_head_text(&loop_badge.label, FontKind::Sans, 10.5, FontWeight::Medium)
                    + 14.0;
            let chip = badge(loop_badge.label, tone, tokens);
            items.push(HeadItem::without_sep(
                chip.with_tooltip(loop_badge.detail),
                width,
            ));
        }
        let before_ticket = items.len();
        if let Some(key) = assigned_issue_key(task) {
            let width = measure_head_text(key, FontKind::Sans.normal(), 11.0, FontWeight::SemiBold);
            items.push(HeadItem::new(
                crate::features::status_chips::issue_linked_text(
                    ctx,
                    key,
                    super::head::head_text_style(
                        FontKind::Sans,
                        FontWeight::SemiBold,
                        tokens.text_primary,
                    ),
                    false,
                )
                .with_style(LayoutStyle::default().shrink(0.0))
                .with_tooltip(format!("This thread is assigned {key}")),
                width,
            ));
        } else {
            let prefixes = ctx
                .state
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.ticket_prefix.clone()))
                .collect();
            if let Some(id) = internal_ticket_id(task, &prefixes) {
                let width =
                    measure_head_text(&id, FontKind::Mono.normal(), 11.0, FontWeight::Medium);
                items.push(HeadItem::new(
                    Element::text(
                        id,
                        super::head::head_text_style(
                            FontKind::Mono,
                            FontWeight::Medium,
                            tokens.text_muted,
                        ),
                    )
                    .with_style(LayoutStyle::default().shrink(0.0))
                    .with_tooltip("Internal ticket"),
                    width,
                ));
            }
        }
        let ticket_at = (items.len() > before_ticket).then_some(before_ticket);
        let auto_fix = is_auto_fix_task(task);
        for source in &task.source_task_ids {
            let name = ctx.state.format_source_thread_ref(source);
            if auto_fix {
                let chip_data = ctx.state.reference_chip(source, &name);
                let width = measure_head_text("Fixes", FontKind::Sans.normal(), 11.0, FontWeight::Regular)
                    + 5.0
                    + measure_head_text(
                        &chip_data.name,
                        FontKind::Sans.normal(),
                        12.5,
                        FontWeight::Medium,
                    )
                    + chip_data.status.as_deref().map_or(0.0, |status| {
                        5.0 + measure_head_text(
                            status,
                            FontKind::Sans.normal(),
                            11.5,
                            FontWeight::Regular,
                        )
                    })
                    + 26.0;
                let row = hstack(5.0)
                    .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
                    .child(meta("Fixes".to_string()).with_style(LayoutStyle::default().shrink(0.0)))
                    .child(status_chip(ctx, "card-source-chip", source, &name));
                items.push(HeadItem::new(row, width));
            } else {
                let label_str = format!("From {name}");
                let width =
                    measure_head_text(&label_str, FontKind::Mono.normal(), 11.0, FontWeight::Medium)
                        + 14.0;
                let chip = self.button(
                    &format!("card-source-chip-{source}"),
                    label_str,
                    ButtonVariant::Ghost,
                    None,
                    UiAction::OpenThreadCard(source.clone()),
                );
                items.push(HeadItem::new(
                    chip.with_label(format!("From source thread {name}"))
                        .with_tooltip(format!("Open source thread {name}")),
                    width,
                ));
            }
        }
        let branch = task.branch.as_deref().filter(|branch| !branch.is_empty());
        match branch.filter(|_| !facts.no_diff && !facts.read_only) {
            Some(branch) => {
                let width = 15.0
                    + measure_head_text(branch, FontKind::Mono.normal(), 11.0, FontWeight::Regular);
                items.push(HeadItem::new(
                    hstack(4.0)
                        .with_style(
                            LayoutStyle::row()
                                .gap(4.0)
                                .align(Align::Center)
                                .min_w(0.0)
                                .max_w_full()
                                .shrink(1.0),
                        )
                        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                        .child(
                            Element::text(
                                branch,
                                super::head::head_text_style(
                                    FontKind::Mono,
                                    FontWeight::Regular,
                                    tokens.text_muted,
                                ),
                            )
                            .ellipsis(),
                        ),
                    width,
                ));
            }
            None => {
                if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
                    let width = measure_head_text(
                        &project,
                        FontKind::Sans.normal(),
                        11.0,
                        FontWeight::Regular,
                    );
                    items.push(HeadItem::new(meta(project).ellipsis(), width));
                }
            }
        }
        if let Some((chip, width)) = super::head::node_chip(ctx, task) {
            items.push(HeadItem::new(chip, width));
        }
        if let Some(model) = model_flag(ctx, task) {
            let models = ctx.state.features.settings.models.as_ref();
            let shown = roger_state::logic::threads::routing_feedback::format_task_routing_badge(
                task, models,
            );
            let parts = roger_state::logic::threads::routing_feedback::task_routing_badge_parts(
                task,
                ctx.state.settings.as_ref(),
                models,
            );
            let width =
                measure_head_text(&shown, FontKind::Sans.normal(), 11.0, FontWeight::Regular)
                    + crate::features::routing_badge::badge_extra_width(&parts)
                    + 14.0;
            items.push(HeadItem::new(model, width));
        }

        let (catch_up_btn, catch_up_w) =
            crate::features::cards::catch_up_head_button(ctx, &task.id);
        let mut right = hstack(8.0).child(catch_up_btn);
        let settled = task.status == OrchTaskStatus::Cancelled
            || task.merged_at.is_some()
            || task.acknowledged_at.is_some();
        if !settled {
            right = right.child(crate::features::cards::head::with_turbo_click(ctx, mode_toggle(
                "card-autonomy-toggle",
                ctx.state.autonomy_tag(&task.id),
                ctx.state.is_autonomous(&task.id),
                UiAction::ToggleCardAutonomy(task.id.clone()),
                ctx.is_hovered("card-autonomy-toggle"),
                tokens,
            ), &task.id));
        }
        if ctx.is_compact() {
            let mut lead = items;
            let mut chips = lead.split_off(1);
            if let Some(at) = ticket_at {
                lead.push(chips.remove(at - 1));
            }
            let elements = |items: Vec<HeadItem>| items.into_iter().map(|i| i.element).collect();
            let head = compact_head(
                ctx,
                "card-head",
                &task.id,
                elements(lead),
                vec![right],
                None,
                elements(chips),
            );
            return head.children(super::head::node_menu(ctx, task));
        }
        let pos_text = format!("{} / {total}", index + 1);
        right = right.child(
            Element::text(
                pos_text.clone(),
                TextStyle {
                    align: TextAlign::Right,
                    ..super::head::head_text_style(
                        FontKind::Mono,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );

        let right_w =
            measure_head_text(&pos_text, FontKind::Mono.normal(), 11.0, FontWeight::Regular)
                + catch_up_w
                + 22.0
                + if settled { 12.0 } else { 110.0 };
        let left = wrap_head_items(
            items,
            super::deck::deck_card_inner_width(ctx, false, false) - right_w,
            tokens,
        );

        Element::row(Role::Region)
            .with_normal_tracking()
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(PAD_X, 11.0))
                    .align(Align::Center)
                    .gap(12.0)
                    .shrink(0.0),
            )
            .child(left)
            .child(right)
            .children(super::head::node_menu(ctx, task))
    }

    fn copy(&self, strip_verification: bool) -> Element {
        let tokens = self.ctx.tokens;
        let title = strip_status_refs(&self.task.title).into_owned();
        let mut copy = section().child(
            Element::text(
                title,
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.32,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_letter_spacing_em(-0.018)
            .with_selectable(Selectable {
                key: format!("review-outcome:{}:title", self.task.id),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            })
            .with_role(Role::Heading)
            .with_test_id("review-title"),
        );
        let reports = self
            .ctx
            .state
            .live_status(self.task)
            .is_some_and(|status| status.text != "Working…");
        if reports {
            copy = copy.children(status_line(self.ctx, self.task));
        }
        copy = copy.children(self.domains());
        if self.outcome_pending {
            return copy.child(
                paragraph(
                    "The review outcome appears once tests have run.".to_string(),
                    13.5,
                    tokens.text_muted,
                    1.55,
                )
                .with_test_id("review-outcome-pending"),
            );
        }

        let outcome = self.ctx.state.review_outcome(self.task, strip_verification);
        let raw = self.state.is_some_and(|c| c.show_raw_summary);
        if raw && !outcome.raw.is_empty() {
            let raw = strip_status_refs(&outcome.raw).into_owned();
            copy = copy.child(
                paragraph(raw, 13.5, tokens.text_primary, 1.55).with_selectable(Selectable {
                    key: format!("review-outcome:{}:raw", self.task.id),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                }),
            );
        } else {
            for (index, block) in outcome.blocks.iter().enumerate() {
                copy = copy.child(self.outcome_block(index, block));
            }
        }
        if outcome.truncated {
            let text = if raw {
                "Show formatted note"
            } else {
                "Show raw note"
            };
            let toggle = self.button(
                "review-raw-toggle",
                text,
                ButtonVariant::Ghost,
                None,
                ReviewAction::ToggleRawSummary(self.id()),
            );
            copy = copy.child(hstack(0.0).child(toggle));
        }
        copy
    }

    fn domains(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let touched = self.ctx.state.touched_domains(&self.task.id);
        if touched.is_empty() || !self.facts.should_diff {
            return None;
        }
        let mut pills = Vec::new();
        for domain in touched.iter().take(MAX_DOMAIN_PILLS) {
            let color = match domain.layer.as_str() {
                "ui" => tokens.accent_text,
                "api" => tokens.accent_color,
                "core" => tokens.warning,
                "data" => tokens.merged,
                "infra" => tokens.success,
                "tools" => tokens.spark,
                _ => tokens.text_secondary,
            };
            let id = format!("review-domain-{}", domain.id);
            let action = ReviewAction::ShowDomain {
                task_id: self.id(),
                paths: domain.paths.clone(),
                label: domain.label.clone(),
            }
            .into();
            pills.push(
                self.pill(&id, &domain.label, action)
                    .with_tooltip(domain.tooltip.clone())
                    .child(dot(color))
                    .child(
                        Element::text(
                            domain.label.clone(),
                            TextStyle {
                                font: FontKind::Sans,
                                size: 11.0,
                                weight: FontWeight::Regular,
                                line_height: 1.4,
                                color: tokens.text_primary,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .ellipsis(),
                    )
                    .child(Element::text(
                        domain.paths.len().to_string(),
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.5,
                            weight: FontWeight::Regular,
                            line_height: 1.4,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )),
            );
        }
        let hidden = touched.len().saturating_sub(MAX_DOMAIN_PILLS);
        if hidden > 0 {
            let more = self.pill(
                "review-domain-more",
                &format!("+{hidden}"),
                self.open(&self.task.id, InspectorTab::Impact),
            );
            let tooltip = format!(
                "View all {} touched domains in Change Impact",
                touched.len()
            );
            pills.push(more.with_tooltip(tooltip).child(Element::text(
                format!("+{hidden}"),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.4,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )));
        }
        let mut strip = wrapping_row(6.0)
            .with_label("Touched domains")
            .children(pills);
        strip.style = strip
            .style
            .w_full()
            .margin(Edges::xy(0.0, 2.0))
            .shrink(0.0);
        Some(strip)
    }

    fn pill(&self, id: &str, name: &str, action: UiAction) -> Element {
        let tokens = self.ctx.tokens;
        let lit = self.ctx.is_hovered(id) || self.ctx.is_focused(id);
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(8.0, 2.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(0.0),
            )
            .with_background(if lit {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(Border::new(
                1.0,
                if lit {
                    tokens.border_medium
                } else {
                    tokens.border_subtle
                },
            ))
            .with_radius(999.0)
    }

    fn outcome_block(&self, index: usize, block: &OutcomeBlock) -> Element {
        let tokens = self.ctx.tokens;
        let body = |runs| self.runs(runs, 13.5, FontWeight::Regular, tokens.text_primary);
        match block {
            OutcomeBlock::Heading(runs) => self
                .runs(runs, 13.5, FontWeight::SemiBold, tokens.text_strong)
                .with_selectable(Selectable {
                    key: format!("review-outcome:{}:{index}", self.task.id),
                    brk: BlockBreak::Paragraph,
                    ..Selectable::default()
                })
                .with_role(Role::Heading),
            OutcomeBlock::Paragraph(runs) => body(runs).with_selectable(Selectable {
                key: format!("review-outcome:{}:{index}", self.task.id),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            }),
            OutcomeBlock::List(items) => Element::column(Role::List)
                .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
                .children(items.iter().enumerate().map(|(item_index, runs)| {
                    let brk = if item_index == 0 {
                        BlockBreak::Paragraph
                    } else {
                        BlockBreak::Line
                    };
                    Element::row(Role::ListItem)
                        .with_style(LayoutStyle::row().w_full().gap(8.0).shrink(0.0))
                        .child(label("•", 13.5, FontWeight::Regular, tokens.text_muted))
                        .child(
                            body(runs)
                                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                                .with_selectable(Selectable {
                                    key: format!(
                                        "review-outcome:{}:{index}/{item_index}",
                                        self.task.id
                                    ),
                                    brk,
                                    prefix: "- ".to_string(),
                                    line_prefix: "  ".to_string(),
                                    ..Selectable::default()
                                }),
                        )
                })),
            OutcomeBlock::Table(source)
            | OutcomeBlock::Callout(source)
            | OutcomeBlock::Code(source) => self.markdown(index, source),
        }
    }

    fn runs(&self, runs: &[OutcomeTextRun], size: f32, weight: FontWeight, ink: Color) -> Element {
        let tokens = self.ctx.tokens;
        let base = TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.55,
            color: ink,
            align: TextAlign::Left,
            wrap: true,
        };
        let marks = status_marks(self.ctx);
        let workspace = self.ctx.state.features.linear.workspace.as_ref();
        let mut spans = Vec::new();
        for run in runs {
            if run.code {
                let mut span = TextSpan::new(strip_status_refs(&run.text).into_owned(), &base);
                if run.bold {
                    span.weight = FontWeight::SemiBold;
                }
                span.font = FontKind::Mono;
                span.size = size - 1.5;
                span.color = tokens.text_strong;
                span.chip = Some(SpanChip {
                    fill: tokens.bg_selected,
                    border: Some(Border::new(1.0, tokens.border_subtle)),
                    radius: 5.0,
                    pad_x: 5.0,
                });
                spans.push(span);
                continue;
            }
            for segment in split_status_refs(&run.text, workspace) {
                let mut span = TextSpan::new(segment.text.as_str(), &base);
                if run.bold {
                    span.weight = FontWeight::SemiBold;
                }
                if let Some(reference) = segment.status_ref {
                    if let Some(mark) = marks(&reference, &segment.text) {
                        let gone = mark.gone;
                        roger_kit::rich::apply_status_mark(&mut span, mark, tokens);
                        span.hover = Some(reference_hover(&reference));
                        if !gone {
                            span.action = Some(
                                DocumentsAction::Event {
                                    document: format!("review-outcome:{}", self.task.id),
                                    task_id: Some(self.id()),
                                    chat_id: None,
                                    event: MdEvent::OpenStatus(reference),
                                }
                                .into(),
                            );
                        }
                    } else if !is_thread_ref(&reference) {
                        if let Some(url) = self.ctx.state.reference_url(&reference) {
                            span.color = tokens.accent_text;
                            span.hover = Some(reference_hover(&reference));
                            span.action = Some(UiAction::Native(
                                roger_core::NativeAction::OpenExternal(url.clone()),
                            ));
                            span.href = Some(url);
                        }
                    }
                } else if let Some(artifact) = segment.artifact {
                    if let Some(resolved) = self
                        .ctx
                        .state
                        .resolve_artifact_target(&artifact, Some(self.task.id.as_str()))
                    {
                        span.color = tokens.accent_text;
                        span.action = Some(
                            DocumentsAction::Event {
                                document: format!("review-outcome:{}", self.task.id),
                                task_id: Some(self.id()),
                                chat_id: None,
                                event: MdEvent::OpenArtifact(resolved.id.clone()),
                            }
                            .into(),
                        );
                    }
                }
                spans.push(span);
            }
        }
        Element::rich_text(roger_core::RichText::new(&base, spans))
    }

    fn markdown(&self, index: usize, source: &str) -> Element {
        let ctx = self.ctx;
        let key = format!("review-note:{}:{index}", self.task.id);
        let view = ctx.state.features.documents.view(&key);
        let (document, task_id) = (key.clone(), self.id());
        let events = move |event| {
            Some(
                DocumentsAction::Event {
                    document: document.clone(),
                    task_id: Some(task_id.clone()),
                    chat_id: None,
                    event,
                }
                .into(),
            )
        };
        let marks = status_marks(ctx);
        let worker = super::run_block::worker(ctx, Some(&self.task.id));
        let mut markdown = MarkdownView::new(&key);
        markdown.run = super::run_block::options(ctx, worker.as_ref());
        markdown.statuses = Some(&marks);
        markdown.events = Some(&events);
        markdown.state = Some(&view);
        markdown.view(source, ctx.tokens)
    }

    fn picker_link(&self, id: &str, text: &str, action: UiAction) -> Element {
        let tokens = self.ctx.tokens;
        let hovered = !self.busy && self.ctx.is_hovered(id);
        let style = TextStyle {
            font: FontKind::Sans,
            size: 11.0,
            weight: FontWeight::Regular,
            line_height: 1.4,
            color: tokens.accent_text,
            align: TextAlign::Left,
            wrap: false,
        };
        let mut span = TextSpan::new(text.to_string(), &style);
        span.underline = hovered;
        let btn = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
            .with_radius(3.0)
            .child(Element::rich_text(roger_core::RichText::new(&style, vec![span])));
        disabled(btn, self.busy)
    }

    fn suggestions(&self) -> Option<Element> {
        let (ctx, task) = (self.ctx, self.task);
        let tokens = ctx.tokens;
        if !self.facts.read_only || task.suggested_actions.is_empty() {
            return None;
        }
        let startable = ctx.state.startable_actions(task).len();
        let selected = ctx.state.selected_actions(task).len();

        let mut head = split_wrapping_row(8.0).child(
            hstack(6.0)
                .child(Element::icon(
                    IconKind::Sparkle,
                    tokens.text_secondary,
                    12.0,
                ))
                .child(
                    label(
                        "Pick work to start",
                        11.0,
                        FontWeight::SemiBold,
                        tokens.text_secondary,
                    )
                    .with_letter_spacing_em(0.02),
                ),
        );
        head.style.flex_shrink = 0.0;
        if startable > 0 {
            let hint = if selected > 0 {
                format!("{selected} of {startable} selected")
            } else {
                "Select one or more".to_string()
            };
            let mut tools = wrapping_row(6.0).child(
                label(hint, 11.0, FontWeight::Regular, tokens.text_muted)
                    .ellipsis()
                    .with_test_id("audit-selection-hint"),
            );
            if selected < startable {
                let action = ReviewAction::SelectSuggestions {
                    task_id: self.id(),
                    all: true,
                };
                tools = tools.child(self.picker_link("audit-select-all", "Select all", action.into()));
            }
            if selected > 0 {
                let action = ReviewAction::SelectSuggestions {
                    task_id: self.id(),
                    all: false,
                };
                tools = tools.child(self.picker_link("audit-clear", "Clear", action.into()));
            }
            head = head.child(tools);
        }
        let mut rows = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .margin(Edges::xy(-PAD_X, 0.0))
                    .shrink(0.0),
            )
            .child(divider(tokens));
        for action in &task.suggested_actions {
            rows = rows.child(self.suggestion(action)).child(divider(tokens));
        }
        Some(
            Element::column(Role::Region)
                .with_label("Pick work to start")
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(divider(tokens))
                .child(
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .w_full()
                                .padding(Edges::new(14.0, 0.0, 0.0, 0.0))
                                .gap(10.0)
                                .shrink(0.0),
                        )
                        .child(head)
                        .child(rows),
                ),
        )
    }

    fn suggestion(&self, action: &OrchSuggestedAction) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let id = format!("audit-action-{}", action.id);
        let started = self.state.is_some_and(|c| c.started.contains(&action.id));
        let holder = ctx
            .state
            .assignment_holder(&self.task.id, action)
            .filter(|_| !started);
        let locked = started || holder.is_some();
        let selected = !locked && self.state.is_some_and(|c| c.selected.contains(&action.id));
        let kind = if started {
            "STARTED".to_string()
        } else if holder.is_some() {
            "ASSIGNED".to_string()
        } else {
            SuggestedActionKind::of(action).label().to_uppercase()
        };
        let name = action.label.clone();

        let mut title_row = wrapping_row(8.0)
            .child(
                label(
                    name.clone(),
                    12.0,
                    if selected {
                        FontWeight::SemiBold
                    } else {
                        FontWeight::Medium
                    },
                    if locked {
                        tokens.text_secondary
                    } else {
                        tokens.text_strong
                    },
                )
                .ellipsis(),
            )
            .child(
                label(
                    kind,
                    10.0,
                    FontWeight::SemiBold,
                    if started {
                        tokens.success
                    } else if selected {
                        tokens.accent_text
                    } else {
                        tokens.text_muted
                    },
                )
                .with_style(LayoutStyle::default().shrink(0.0))
                .with_letter_spacing_em(0.04),
            );
        title_row.style = title_row.style.w_full().shrink(0.0);
        let mut copy = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(2.0))
            .child(title_row);
        if let Some(holder) = holder {
            let title = strip_status_refs(&holder.title).into_owned();
            let open = self
                .picker_link(
                    &format!("review-open-thread-{}", action.id),
                    "Open thread",
                    UiAction::OpenThreadCard(holder.id.clone()),
                )
                .with_label(format!("Open thread {title}"));
            let note = format!("Being worked on in “{title}”.");
            let mut holder_row = wrapping_row(5.0)
                .child(label(note, 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis())
                .child(open);
            holder_row.style = holder_row.style.w_full().shrink(0.0);
            copy = copy.child(holder_row);
        } else if let Some(text) = action.description.as_deref().filter(|d| !d.is_empty()) {
            copy = copy.child(status_linked_text(
                ctx,
                &self.task.id,
                text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.4,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: true,
                },
                true,
            ));
        }
        let error = self.state.and_then(|c| c.start_errors.get(&action.id));
        if let Some(error) = error.filter(|_| !locked) {
            copy = copy.child(paragraph(error.clone(), 11.0, tokens.danger, 1.4));
        }

        let tick = if holder.is_some() {
            let x0 = 0.75;
            let y0 = 0.75;
            let x1 = 14.25;
            let y1 = 14.25;
            let r = 3.25;
            let path = VectorPath::default()
                .move_to(Point::new(x0 + r, y0))
                .line_to(Point::new(x1 - r, y0))
                .quad_to(Point::new(x1, y0), Point::new(x1, y0 + r))
                .line_to(Point::new(x1, y1 - r))
                .quad_to(Point::new(x1, y1), Point::new(x1 - r, y1))
                .line_to(Point::new(x0 + r, y1))
                .quad_to(Point::new(x0, y1), Point::new(x0, y1 - r))
                .line_to(Point::new(x0, y0 + r))
                .quad_to(Point::new(x0, y0), Point::new(x0 + r, y0))
                .close();
            let cmd = PaintCommand::Path {
                path: path.into(),
                fill: None,
                stroke: Some(Stroke {
                    width: 1.5,
                    color: tokens.border_medium.with_alpha(tokens.border_medium.a * 0.72),
                    dash: Some((3.0, 2.5)),
                }),
            };
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .w(15.0)
                        .h(15.0)
                        .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(
                    Element::drawing(vec![cmd])
                        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
                )
        } else {
            let border = if selected {
                Border::new(1.5, tokens.accent_text)
            } else if started {
                Border::new(1.5, Color::TRANSPARENT)
            } else {
                Border::new(1.5, tokens.border_medium)
            };
            let mut tick = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(15.0)
                        .h(15.0)
                        .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_border(border)
                .with_radius(4.0);
            if selected {
                tick = tick
                    .with_background(tokens.accent_text)
                    .child(Element::icon(IconKind::Check, tokens.bg_surface, 11.0));
            } else if started {
                tick = tick.child(Element::icon(IconKind::Check, tokens.success, 12.0));
            }
            tick
        };

        let role = if locked {
            Role::ListItem
        } else {
            Role::Button
        };
        let hovered = !locked && ctx.is_hovered(&id);
        let mut row = Element::row(role)
            .with_test_id(id)
            .with_label(name)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(PAD_X, 11.0))
                    .gap(11.0)
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .child(tick)
            .child(copy);
        if selected {
            row = row.with_background(tokens.accent_soft.with_alpha(tokens.accent_soft.a * 0.45));
        } else if hovered {
            row = row.with_background(tokens.bg_surface_hover);
        }
        if locked {
            return row;
        }
        let toggle = ReviewAction::ToggleSuggestion {
            task_id: self.id(),
            action_id: action.id.clone(),
        };
        let row = row
            .with_action(toggle.into())
            .with_focusable(true)
            .with_checked(Some(selected))
            .with_cursor(CursorKind::Pointer);
        disabled(row, self.busy)
    }

    fn warning(&self) -> Option<Element> {
        let ready = self.task.status == OrchTaskStatus::ReadyToShip;
        let activity = self.task.current_activity.as_deref()?;
        if !ready || activity.is_empty() {
            return None;
        }
        let tokens = self.ctx.tokens;
        let text = strip_status_refs(activity);
        Some(
            section().child(
                Element::row(Role::Alert)
                    .with_test_id("review-warning")
                    .with_label(text.as_ref())
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(12.0, 8.0))
                            .gap(8.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(tokens.warning.with_alpha(0.14))
                    .with_border(Border::new(1.0, tokens.warning.with_alpha(0.36)))
                    .with_radius(8.0)
                    .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 13.0))
                    .child(
                        paragraph(text.as_ref(), 12.0, tokens.text_primary, 1.4)
                            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0))
                            .with_selectable(Selectable {
                                key: format!("review-outcome:{}:warning", self.task.id),
                                brk: BlockBreak::Paragraph,
                                ..Selectable::default()
                            }),
                    ),
            ),
        )
    }

    fn target_repo(&self) -> Option<Element> {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let show_repo = !ctx.state.projects.is_empty();
        let show_node =
            !ctx.state.workers.is_empty() || ctx.state.review_target_node(self.task).is_some();
        if !self.facts.read_only || (!show_repo && !show_node) {
            return None;
        }
        let mut row = wrapping_row(6.0).with_test_id("audit-target-repo-row");
        row.style = row
            .style
            .w_full()
            .padding(Edges::new(10.0, 0.0, 0.0, 0.0))
            .shrink(0.0);
        let mut popovers: Vec<Element> = Vec::new();

        if show_repo {
            let chosen = ctx.state.review_target_project(self.task);
            let name = ctx
                .state
                .projects
                .iter()
                .find(|p| p.id == chosen)
                .map_or("No repo (Research)", |p| p.name.as_str());
            let chip = "audit-target-repo-chip";
            let menu_id = "review-repo-menu";
            let toggle = UiAction::Ui(UiCommand::TogglePopover {
                id: menu_id.to_string(),
                anchor: AnchorTo::Node(chip.to_string()),
            });
            let trigger = button_with_kbd(
                chip,
                name,
                ButtonVariant::Secondary,
                None,
                Some(IconKind::ChevronDown),
                None,
                toggle,
                ctx.is_hovered(chip),
                ctx.is_focused(chip),
                tokens,
            )
            .with_label(format!("Target repository: {name}"));
            let item = |id: String, name: &str, project: &str| {
                let pick = ReviewAction::SetTargetProject {
                    task_id: self.id(),
                    project_id: project.to_string(),
                };
                MenuItem::new(id, name, pick.into()).checked(chosen == project)
            };
            let none = item(
                "audit-target-repo-opt-none".to_string(),
                "No repo (Research)",
                "",
            );
            let repos = ctx.state.projects.iter().map(|project| {
                let id = format!("audit-target-repo-opt-{}", project.id);
                item(id, &project.name, &project.id)
            });
            let items = std::iter::once(none).chain(repos).collect();
            row = row
                .child(label(
                    "Target repo",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_muted,
                ))
                .child(disabled(trigger, self.busy));
            if let Some(list) = menu(ctx.ui, menu_id, Placement::default(), items, tokens) {
                popovers.push(list);
            }
            if self.task.project_id.is_none() && chosen.is_empty() && !show_node {
                row = row.child(
                    label(
                        "Pick a repo to land code, or stay repo-less",
                        11.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )
                    .ellipsis(),
                );
            }
        }

        if show_node {
            let effective_node = ctx.state.review_effective_node(self.task);
            let node_name = super::head::node_label(ctx, Some(&effective_node));
            let chip = "audit-target-node-chip";
            let menu_id = "review-node-menu";
            let toggle = UiAction::Ui(UiCommand::TogglePopover {
                id: menu_id.to_string(),
                anchor: AnchorTo::Node(chip.to_string()),
            });
            let trigger = button_with_kbd(
                chip,
                &node_name,
                ButtonVariant::Secondary,
                Some(IconKind::Server),
                Some(IconKind::ChevronDown),
                None,
                toggle,
                ctx.is_hovered(chip),
                ctx.is_focused(chip),
                tokens,
            )
            .with_label(format!("Target machine: {node_name}"));
            let task_id = self.id();
            let items = super::head::node_menu_items(
                ctx,
                "audit-target-node-opt",
                Some(effective_node.as_str()),
                move |node_id| {
                    ReviewAction::SetTargetNode {
                        task_id: task_id.clone(),
                        node_id,
                    }
                    .into()
                },
            );
            row = row
                .child(label(
                    "Machine",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_muted,
                ))
                .child(disabled(trigger, self.busy));
            if let Some(list) = menu(ctx.ui, menu_id, Placement::default(), items, tokens) {
                popovers.push(list);
            }
        }

        Some(section().child(divider(tokens)).child(row).children(popovers))
    }

    fn composer(&self) -> Element {
        let ctx = self.ctx;
        let (task, facts) = (self.task, &self.facts);
        let field = review_field(&task.id);
        let draft = review_draft(&task.id);
        let title = strip_status_refs(&task.title);
        let placeholder = if facts.push_failed {
            "Tell the agent what to do about the failed push, paste an image, or quote text above…"
                .to_string()
        } else if facts.read_only {
            match ctx.state.selected_actions(task).len() {
                0 if task.suggested_actions.is_empty() => {
                    "Optional direction for the Plan thread, or ask a follow-up in this thread…"
                        .to_string()
                }
                0 => "Describe something else to start, or ask a follow-up…".to_string(),
                1 => "Optional extra direction for this thread…".to_string(),
                many => format!("Optional extra direction for all {many} threads…"),
            }
        } else if facts.no_diff {
            "Run another test, ask a follow-up, paste an image, or quote text above…".to_string()
        } else {
            "Anything to add? Ask for tweaks, paste an image, or quote text above…".to_string()
        };
        let holding = ctx.state.hold_offer(self.deck).is_some();
        let send_label = if holding {
            "Hold card".to_string()
        } else if facts.read_only && !facts.push_failed {
            self.read_only_primary().label
        } else {
            "Send follow-up".to_string()
        };
        let name = if facts.read_only {
            format!("Direction for a new Plan thread or follow-up on {title}")
        } else {
            format!("Follow up on {title}")
        };
        let props = Composer {
            field: &field,
            draft: &draft,
            value: ctx.state.field_text(&field),
            placeholder: &placeholder,
            lines: 1..=6,
            submit: if holding {
                CardsAction::Hold(HoldAction::Hold(self.deck.id.clone())).into()
            } else {
                ReviewAction::Submit(task.id.clone()).into()
            },
            send_label: &send_label,
            stop: None,
            catch_all: false,
        };
        Element::column(Role::Region)
            .with_label(name)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(flat_composer(ctx, &props))
    }

    fn status_line(&self) -> Element {
        let tokens = self.ctx.tokens;
        let (task, facts) = (self.task, &self.facts);
        let base = &facts.base_branch;
        let muted = tokens.text_muted;
        let mut parts: Vec<(String, Color, bool)> = Vec::new();
        if facts.push_failed {
            parts.push((format!("✓ Merged locally into {base}"), tokens.success, true));
            parts.push((format!("Push to origin/{base} pending"), muted, true));
        } else {
            let status = task.status.label();
            parts.push(if task.status == OrchTaskStatus::Testing {
                (status.to_string(), muted, true)
            } else if self.has_conflicts() {
                (format!("Conflicts with {base}"), tokens.danger, true)
            } else if self.held_by_tests() {
                ("Not merged".to_string(), tokens.warning, true)
            } else if task.status == OrchTaskStatus::ReadyToShip {
                (status.to_string(), tokens.warning, true)
            } else {
                (format!("✓ {status}"), tokens.success, true)
            });
            let project = self.ctx.state.project_name_for(task.project_id.as_deref());
            parts.extend(project.map(|name| (name, muted, true)));
            if facts.untracked {
                let text = "No worktree recorded, so any branch needs merging by hand";
                parts.push((text.to_string(), muted, true));
            } else if facts.no_diff {
                parts.push(("No repo changes".to_string(), muted, true));
            } else if let Some(stats) = facts.diff_stats {
                parts.push((format!("+{}", stats.additions), tokens.success, true));
                parts.push((format!("-{}", stats.deletions), tokens.danger, false));
                let files = if stats.files == 1 { "file" } else { "files" };
                parts.push((format!("{} {files}", stats.files), muted, true));
            }
        }
        let shown = self.ctx.state.card_artifacts(&task.id, None);
        let artifacts = self.artifact_count();
        if let Some(shown) = shown.filter(|s| s.hidden > 0) {
            let visible = shown.ids.len();
            let total = visible + shown.hidden;
            parts.push((format!("{visible} of {total} artifacts shown"), muted, true));
        } else if artifacts > 0 {
            let noun = if artifacts == 1 {
                "artifact"
            } else {
                "artifacts"
            };
            parts.push((format!("{artifacts} {noun}"), muted, true));
        }
        let text = parts
            .iter()
            .map(|(text, _, _)| text.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut status = wrapping_row(6.0)
            .with_test_id("review-status")
            .with_label(text);
        status.style = status.style.w_full().shrink(0.0);
        let testing = !facts.push_failed && task.status == OrchTaskStatus::Testing;
        for (index, (text, color, sep_before)) in parts.into_iter().enumerate() {
            if index > 0 && sep_before {
                status = status.child(label("·", 11.0, FontWeight::Regular, muted));
            } else if index == 0 && testing {
                status = status.child(Element::icon(IconKind::Loader2, muted, 10.0));
            }
            status = status.child(label(text, 11.0, FontWeight::Regular, color).ellipsis());
        }
        section().child(status)
    }
}
