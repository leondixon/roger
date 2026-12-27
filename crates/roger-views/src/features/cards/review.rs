mod checks;
mod decide;
mod run;

use crate::features::cards::artifacts::{build_artifact_stage, ArtifactStage, DiffPills};
use crate::features::cards::{flat_composer, model_flag};
use crate::features::composer::Composer;
use crate::features::status_chips::{relations_strip, status_marks};
use crate::main_view::RenderCtx;
use decide::{close_confirm, footer, recovery};
use roger_core::{MdEvent, CardsAction, HoldAction, 
    AnchorTo, ArtifactStageAction, Border, Color, CursorKind, DocumentsAction, Edges, FontKind,
    FontWeight, IconKind, InspectorAction, InspectorTab, ReviewAction, Role, SpanChip, TextAlign,
    TextSpan, TextStyle, UiAction, UiCommand,
};
use roger_kit::rich::reference_hover;
use roger_kit::{
    badge, button, button_with_kbd, divider, hstack, label, menu, mode_toggle, paragraph,
    rich::MarkdownView, scroll_area, spacer, ButtonVariant, MenuItem, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement};
use roger_protocol::{OrchSuggestedAction, OrchTask, OrchTaskStatus};
use roger_state::features::review::{
    review_draft, review_field, ReviewBusy, ReviewCard, ReviewFacts,
};
use roger_state::features::status_chips::reference_segments;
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

fn lines(items: Vec<Element>, per_line: usize) -> Element {
    let mut column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        column = column.child(line().children(items.by_ref().take(per_line)));
    }
    column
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
        deck,
    };

    let mut body = scroll_area(ctx.ui, "review-body", ctx.tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(18.0, PAD_X, 14.0, PAD_X))
                .gap(12.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(card.copy());
    body = body.children(checks::checks_strip(ctx, card.task));
    body = body.children(card.work());
    body = body.children(card.suggestions());
    body = body.children(card.warning());
    body = body.children(card.target_repo());
    if !card.facts.push_failed {
        body = body.child(card.composer());
        body = body.child(card.status_line());
    }

    base.child(card.head((active_idx, total)))
        .children(relations_strip(ctx, card.task, false))
        .child(divider(ctx.tokens))
        .child(body)
        .children(recovery(&card))
        .children(close_confirm(&card))
        .child(footer(&card))
}

impl Card<'_, '_> {
    fn work(&self) -> Vec<Element> {
        let ctx = self.ctx;
        let (state, id) = (ctx.state, self.task.id.as_str());
        let shown = state.card_artifacts(id, None);
        let artifacts: Vec<_> = shown
            .into_iter()
            .flat_map(|shown| &shown.ids)
            .filter_map(|id| state.artifact_by_id(id))
            .collect();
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
                    .map(|latest| InspectorAction::ShowArtifact(latest).into()),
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
        let meta = |text: String| label(text, 11.0, FontWeight::Regular, tokens.text_muted);
        let (kind, color) = if facts.push_failed {
            ("Push failed", tokens.warning)
        } else if facts.read_only {
            let kind = if facts.audit { "Audit" } else { "Research" };
            (kind, tokens.warning)
        } else {
            ("Review", tokens.accent_text)
        };
        let narrow = crate::main_view::deck_card_inner_width(ctx, false, false) < 420.0;
        let row_style = || {
            LayoutStyle::row()
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .clip()
        };
        let mut left = Element::row(Role::Region)
            .with_style(if narrow {
                row_style()
            } else {
                row_style().grow(1.0)
            })
            .child(
                hstack(6.0)
                    .child(dot(color))
                    .child(label(kind, 11.0, FontWeight::SemiBold, color).with_test_id("review-kind")),
            );
        if facts.read_only && !facts.push_failed {
            left = left.child(meta("Read-only".to_string()));
        }
        if is_auto_fix_task(task) {
            left = left.child(badge("Auto-fix", Tone::Accent, tokens));
        }
        if let Some(loop_badge) = describe_task_loop_badge(task) {
            let tone = match loop_badge.tone {
                LoopBadgeTone::Accent => Tone::Accent,
                LoopBadgeTone::Success => Tone::Success,
                LoopBadgeTone::Warning => Tone::Warning,
                LoopBadgeTone::Danger => Tone::Danger,
                LoopBadgeTone::Neutral => Tone::Neutral,
            };
            let chip = badge(loop_badge.label, tone, tokens);
            left = left.child(chip.with_tooltip(loop_badge.detail));
        }
        if let Some(key) = assigned_issue_key(task) {
            left = left.child(
                label(key, 11.0, FontWeight::SemiBold, tokens.text_primary)
                    .with_tooltip(format!("This thread is assigned {key}")),
            );
        } else {
            let prefixes = ctx
                .state
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.ticket_prefix.clone()))
                .collect();
            if let Some(id) = internal_ticket_id(task, &prefixes) {
                left = left.child(
                    Element::text(
                        id,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.0,
                            weight: FontWeight::Medium,
                            line_height: 1.3,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .with_tooltip("Internal ticket"),
                );
            }
        }
        for source in &task.source_task_ids {
            let name = ctx.state.format_source_thread_ref(source);
            let chip = self.button(
                &format!("card-source-chip-{source}"),
                format!("From {name}"),
                ButtonVariant::Ghost,
                None,
                self.open(source, InspectorTab::Activity),
            );
            left = left.child(
                chip.with_label(format!("From source thread {name}"))
                    .with_tooltip(format!("Open source thread {name}")),
            );
        }
        let branch = task.branch.as_deref().filter(|branch| !branch.is_empty());
        let location = match branch.filter(|_| !facts.no_diff && !facts.read_only) {
            Some(branch) => Some(
                hstack(4.0)
                    .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                    .child(Element::text(
                        branch,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.0,
                            weight: FontWeight::Regular,
                            line_height: 1.3,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )),
            ),
            None => ctx
                .state
                .project_name_for(task.project_id.as_deref())
                .map(&meta),
        };
        let node = task
            .node_name
            .as_deref()
            .filter(|node| !node.is_empty())
            .map(|node| {
                hstack(4.0)
                    .with_tooltip(format!("Runs on {node}"))
                    .child(Element::icon(IconKind::Server, tokens.text_muted, 11.0))
                    .child(meta(node.to_string()))
            });
        let model = model_flag(ctx, task);

        let left = if narrow {
            let mut col = Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(4.0))
                .child(left);
            if location.is_some() || node.is_some() {
                col = col.child(
                    Element::row(Role::Region)
                        .with_style(row_style())
                        .children(location)
                        .children(node),
                );
            }
            if let Some(model) = model {
                col = col.child(
                    Element::row(Role::Region)
                        .with_style(row_style())
                        .child(model),
                );
            }
            col
        } else {
            left.children(location).children(node).children(model)
        };

        let mut right = hstack(8.0);
        let settled = task.status == OrchTaskStatus::Cancelled
            || task.merged_at.is_some()
            || task.acknowledged_at.is_some();
        if !settled {
            right = right.child(mode_toggle(
                "card-autonomy-toggle",
                ctx.state.autonomy_tag(&task.id),
                ctx.state.is_autonomous(&task.id),
                UiAction::ToggleCardAutonomy(task.id.clone()),
                ctx.is_hovered("card-autonomy-toggle"),
                tokens,
            ));
        }
        right = right.child(Element::text(
            format!("{} / {total}", index + 1),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Right,
                wrap: false,
            },
        ));

        Element::row(Role::Region)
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
    }

    fn copy(&self) -> Element {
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
            .with_role(Role::Heading)
            .with_test_id("review-title"),
        );
        copy = copy.children(self.domains());

        let outcome = self.ctx.state.review_outcome(self.task);
        let raw = self.state.is_some_and(|c| c.show_raw_summary);
        if raw && !outcome.raw.is_empty() {
            let raw = strip_status_refs(&outcome.raw).into_owned();
            copy = copy.child(paragraph(raw, 13.5, tokens.text_primary, 1.45));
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
                    .child(label(
                        domain.label.clone(),
                        11.5,
                        FontWeight::Medium,
                        tokens.text_primary,
                    ))
                    .child(label(
                        domain.paths.len().to_string(),
                        11.0,
                        FontWeight::Regular,
                        tokens.text_muted,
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
            pills.push(more.with_tooltip(tooltip).child(label(
                format!("+{hidden}"),
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            )));
        }
        Some(lines(pills, 3).with_label("Touched domains"))
    }

    fn pill(&self, id: &str, name: &str, action: UiAction) -> Element {
        let tokens = self.ctx.tokens;
        let pill = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(8.0, 3.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(10.0);
        if self.ctx.is_hovered(id) || self.ctx.is_focused(id) {
            pill.with_background(tokens.bg_surface_hover)
        } else {
            pill
        }
    }

    fn outcome_block(&self, index: usize, block: &OutcomeBlock) -> Element {
        let tokens = self.ctx.tokens;
        let body = |runs| self.runs(runs, 13.5, FontWeight::Regular, tokens.text_primary);
        match block {
            OutcomeBlock::Heading(runs) => self
                .runs(runs, 13.5, FontWeight::SemiBold, tokens.text_strong)
                .with_role(Role::Heading),
            OutcomeBlock::Paragraph(runs) => body(runs),
            OutcomeBlock::List(items) => Element::column(Role::List)
                .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
                .children(items.iter().map(|runs| {
                    Element::row(Role::ListItem)
                        .with_style(LayoutStyle::row().w_full().gap(8.0).shrink(0.0))
                        .child(label("•", 13.5, FontWeight::Regular, tokens.text_muted))
                        .child(body(runs).with_style(LayoutStyle::default().grow(1.0).min_w(0.0)))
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
            line_height: 1.45,
            color: ink,
            align: TextAlign::Left,
            wrap: true,
        };
        let marks = status_marks(self.ctx);
        let pieces = runs.iter().flat_map(|run| {
            reference_segments(&run.text)
                .into_iter()
                .map(move |segment| (run, segment))
        });
        let spans = pieces
            .map(|(run, (text, reference))| {
                let mut span = TextSpan::new(strip_status_refs(text).into_owned(), &base);
                if run.bold {
                    span.weight = FontWeight::SemiBold;
                }
                if run.code {
                    span.font = FontKind::Mono;
                    span.size = size - 1.5;
                    span.color = tokens.text_strong;
                    span.chip = Some(SpanChip {
                        fill: tokens.bg_selected,
                        border: Some(Border::new(1.0, tokens.border_subtle)),
                        radius: 5.0,
                        pad_x: 5.0,
                    });
                }
                let mark =
                    reference.and_then(|reference| Some((reference, marks(reference, text)?)));
                if let Some((reference, mark)) = mark {
                    span.text = mark.text;
                    span.hover = Some(reference_hover(reference));
                    span.color = tokens.text_primary;
                    span.chip = Some(SpanChip {
                        fill: mark.tone.with_alpha(0.14),
                        border: Some(Border::new(1.0, mark.tone.with_alpha(0.55))),
                        radius: 6.0,
                        pad_x: 6.0,
                    });
                    span.action = Some(
                        DocumentsAction::Event {
                            document: format!("review-outcome:{}", self.task.id),
                            task_id: Some(self.id()),
                            event: MdEvent::OpenStatus(reference.to_string()),
                        }
                        .into(),
                    );
                }
                span
            })
            .collect();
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
                    event,
                }
                .into(),
            )
        };
        let marks = status_marks(ctx);
        let mut markdown = MarkdownView::new(&key);
        markdown.statuses = Some(&marks);
        markdown.events = Some(&events);
        markdown.state = Some(&view);
        markdown.view(source, ctx.tokens)
    }

    fn suggestions(&self) -> Option<Element> {
        let (ctx, task) = (self.ctx, self.task);
        let tokens = ctx.tokens;
        if !self.facts.read_only || task.suggested_actions.is_empty() {
            return None;
        }
        let startable = ctx.state.startable_actions(task).len();
        let selected = ctx.state.selected_actions(task).len();

        let mut head = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
            .child(Element::icon(
                IconKind::Sparkle,
                tokens.text_secondary,
                12.0,
            ))
            .child(label(
                "Pick work to start",
                11.5,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(spacer());
        if startable > 0 {
            let hint = if selected > 0 {
                format!("{selected} of {startable} selected")
            } else {
                "Select one or more".to_string()
            };
            head = head.child(
                label(hint, 11.0, FontWeight::Regular, tokens.text_muted)
                    .with_test_id("audit-selection-hint"),
            );
            let select = |id, text, all| {
                let action = ReviewAction::SelectSuggestions {
                    task_id: self.id(),
                    all,
                };
                let button = self.button(id, text, ButtonVariant::Ghost, None, action);
                disabled(button, self.busy)
            };
            if selected < startable {
                head = head.child(select("audit-select-all", "Select all", true));
            }
            if selected > 0 {
                head = head.child(select("audit-clear", "Clear", false));
            }
        }
        let mut rows = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens));
        for action in &task.suggested_actions {
            rows = rows.child(self.suggestion(action)).child(divider(tokens));
        }
        Some(
            section()
                .with_label("Pick work to start")
                .child(head)
                .child(rows),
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

        let mut copy = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(8.0).align(Align::Center))
                    .child(label(
                        name.clone(),
                        12.5,
                        if selected {
                            FontWeight::SemiBold
                        } else {
                            FontWeight::Medium
                        },
                        tokens.text_strong,
                    ))
                    .child(label(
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
                    )),
            );
        if let Some(holder) = holder {
            let title = strip_status_refs(&holder.title).into_owned();
            let open = self.button(
                &format!("review-open-thread-{}", action.id),
                "Open thread",
                ButtonVariant::Ghost,
                None,
                self.open(&holder.id, InspectorTab::Activity),
            );
            let note = format!("Being worked on in “{title}”.");
            copy = copy
                .child(paragraph(note, 11.5, tokens.text_muted, 1.4))
                .child(hstack(0.0).child(open.with_label(format!("Open thread {title}"))));
        } else if let Some(text) = action.description.as_deref().filter(|d| !d.is_empty()) {
            copy = copy.child(paragraph(text, 11.5, tokens.text_secondary, 1.4));
        }
        let error = self.state.and_then(|c| c.start_errors.get(&action.id));
        if let Some(error) = error.filter(|_| !locked) {
            copy = copy.child(paragraph(error.clone(), 11.5, tokens.danger, 1.4));
        }

        let mut tick = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(14.0)
                    .h(14.0)
                    .margin(Edges::new(2.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(4.0);
        if selected {
            tick = tick
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0));
        } else if started {
            tick = tick.child(Element::icon(IconKind::Check, tokens.success, 10.0));
        }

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
                    .padding(Edges::xy(2.0, 10.0))
                    .gap(10.0)
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .child(tick)
            .child(copy);
        if selected {
            row = row.with_background(tokens.accent_soft).with_radius(6.0);
        } else if hovered {
            row = row.with_background(tokens.bg_surface_hover).with_radius(6.0);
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
                            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                    ),
            ),
        )
    }

    fn target_repo(&self) -> Option<Element> {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        if !self.facts.read_only || ctx.state.projects.is_empty() {
            return None;
        }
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

        let mut row = line()
            .with_test_id("audit-target-repo-row")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(10.0, 0.0, 0.0, 0.0))
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label(
                "Target repo",
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            ))
            .child(disabled(trigger, self.busy));
        if self.task.project_id.is_none() && chosen.is_empty() {
            row = row.child(label(
                "Pick a repo to land code, or stay repo-less",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        let list = menu(ctx.ui, menu_id, Placement::default(), items, tokens);
        Some(section().child(divider(tokens)).child(row).children(list))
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
        let mut parts: Vec<(String, Color)> = Vec::new();
        if facts.push_failed {
            parts.push((format!("✓ Merged locally into {base}"), tokens.success));
            parts.push((format!("Push to origin/{base} pending"), muted));
        } else {
            let status = task.status.label();
            parts.push(if task.status == OrchTaskStatus::Testing {
                (status.to_string(), muted)
            } else if self.has_conflicts() {
                (format!("Conflicts with {base}"), tokens.danger)
            } else if task.status == OrchTaskStatus::ReadyToShip {
                (status.to_string(), tokens.warning)
            } else {
                (format!("✓ {status}"), tokens.success)
            });
            let project = self.ctx.state.project_name_for(task.project_id.as_deref());
            parts.extend(project.map(|name| (name, muted)));
            if facts.untracked {
                let text = "No worktree recorded, so any branch needs merging by hand";
                parts.push((text.to_string(), muted));
            } else if facts.no_diff {
                parts.push(("No repo changes".to_string(), muted));
            } else if let Some(stats) = facts.diff_stats {
                parts.push((format!("+{}", stats.additions), tokens.success));
                parts.push((format!("-{}", stats.deletions), tokens.danger));
                let files = if stats.files == 1 { "file" } else { "files" };
                parts.push((format!("{} {files}", stats.files), muted));
            }
        }
        let artifacts = self.artifact_count();
        if artifacts > 0 {
            let noun = if artifacts == 1 {
                "artifact"
            } else {
                "artifacts"
            };
            parts.push((format!("{artifacts} {noun}"), muted));
        }
        let text = parts
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut status = line().with_test_id("review-status").with_label(text);
        let testing = !facts.push_failed && task.status == OrchTaskStatus::Testing;
        for (index, (text, color)) in parts.into_iter().enumerate() {
            if index > 0 {
                status = status.child(label("·", 11.0, FontWeight::Regular, muted));
            } else if testing {
                status = status.child(Element::icon(IconKind::Loader2, muted, 10.0));
            }
            status = status.child(label(text, 11.0, FontWeight::Regular, color));
        }
        section().child(status)
    }
}
