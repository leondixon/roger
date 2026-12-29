use super::artifacts::{
    artifact_display_icon, test_results_badge_style, test_results_failing_preview,
};
use super::note::box_composer;
use super::shell::{body, markdown, prose, CardButton};
use super::deck::deck_card_inner_width;
use crate::features::composer::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, CardsAction, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind,
    InspectorAction, ResultsAction, Role, Shadow, TextAlign, TextStyle, ThemeMode, UiAction,
    UiCommand,
};
use roger_kit::{
    badge, divider, hstack, label, popover, scroll_area, scroll_scope, spacer, split_wrapping_row,
    wrapping_row, ButtonVariant, Tone,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{OrchArtifact, OrchDecision, OrchTask};
use roger_state::features::cards::decision_draft_key;
use roger_state::fields::note_field;
use crate::features::routing_badge::{task_classification_badge, BadgeSize};
use roger_state::logic::threads::routing_feedback::format_task_routing_badge;
use roger_state::logic::threads::artifacts::list_thread_files;
use roger_state::logic::threads::subthreads::{
    build_compare_fact_rows, button_name, continue_label, describe_result_counts,
    pick_result_artifact, plan_label, short_subthread_names, subthread_state, summary_line,
    CompareFactInput, CompareFactRow, SubthreadState,
};
use roger_state::DeckCard;

const REPO_MENU: &str = "results-repo-menu";

fn action(action: ResultsAction) -> UiAction {
    CardsAction::Results(action).into()
}

struct Results<'a> {
    ctx: &'a RenderCtx<'a>,
    decision: &'a OrchDecision,
    task: &'a OrchTask,
    subs: Vec<&'a OrchTask>,
    names: Vec<&'a str>,
    picked: Vec<&'a OrchTask>,
    busy: bool,
    locked: bool,
    inner_w: f32,
}

impl<'a> Results<'a> {
    fn name(&self, sub: &OrchTask) -> &'a str {
        self.subs
            .iter()
            .position(|known| known.id == sub.id)
            .map_or("", |at| self.names[at])
    }

    fn picked_names(&self) -> Vec<&'a str> {
        self.picked.iter().map(|sub| self.name(sub)).collect()
    }

    fn picked_ids(&self) -> Vec<String> {
        self.picked.iter().map(|sub| sub.id.clone()).collect()
    }

    fn files(&self, task_id: &str, heading: &str, inline: bool) -> Option<Element> {
        let state = self.ctx.state;
        let tokens = self.ctx.tokens;
        let made: Vec<OrchArtifact> = state
            .artifacts
            .iter()
            .filter(|artifact| artifact.task_id == task_id)
            .cloned()
            .collect();
        let files = list_thread_files(&made);
        if files.is_empty() {
            return None;
        }
        let mut list = if inline {
            let mut row = wrapping_row(6.0).with_role(Role::List).with_label(heading);
            row.style = row.style.grow(1.0).shrink(1.0).min_w(0.0);
            row
        } else {
            Element::column(Role::List)
                .with_label(heading)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::all(5.0))
                        .gap(1.0)
                        .shrink(0.0),
                )
        };
        let mut inline_failures: Vec<Element> = Vec::new();
        for artifact in files {
            let id = format!("results-file-{}", artifact.id);
            let hovered = self.ctx.is_hovered(&id);
            let focused = self.ctx.is_focused(&id);
            let fg = if hovered || inline {
                tokens.text_strong
            } else {
                tokens.text_secondary
            };
            let kind = roger_state::logic::threads::design_canvas::artifact_kind_label(&artifact.kind);
            if artifact.kind == "test_results" {
                let parsed = state.parsed_test_results(artifact);
                let (summary, icon, tone) = match parsed.as_deref() {
                    Some(parsed) => {
                        let (icon, tone) = test_results_badge_style(parsed.outcome);
                        (parsed.pill_summary(), icon, tone)
                    }
                    None => (artifact.title.clone(), IconKind::CheckCircle2, None),
                };
                let (bg, border, icon_color, summary_color) = match tone {
                    Some(tone) => {
                        let (bg, border, fg_tone) = tone.colors(tokens);
                        (
                            if hovered { bg.with_alpha(0.24) } else { bg },
                            Some(border),
                            fg_tone,
                            fg_tone,
                        )
                    }
                    None => (
                        if hovered {
                            tokens.bg_selected
                        } else if inline {
                            tokens.bg_elevated
                        } else {
                            Color::TRANSPARENT
                        },
                        inline.then_some(tokens.border_medium),
                        fg,
                        fg,
                    ),
                };
                let mut item_style = LayoutStyle::row()
                    .padding(Edges::xy(6.0, 4.0))
                    .gap(7.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .clip();
                item_style = if inline {
                    item_style.max_w_full().shrink(1.0)
                } else {
                    item_style.w_full().shrink(0.0)
                };
                let mut item = Element::row(Role::Button)
                    .with_test_id(&id)
                    .with_label(format!("{}: {summary}", artifact.title))
                    .with_tooltip(format!("{kind}: {} — {summary}", artifact.title))
                    .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
                    .with_focusable(true)
                    .with_focused(focused)
                    .with_cursor(CursorKind::Pointer)
                    .with_radius(6.0)
                    .with_background(bg)
                    .with_style(item_style)
                    .child(Element::icon(icon, icon_color, 12.0))
                    .child(
                        Element::text(
                            summary,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 11.0,
                                weight: FontWeight::Medium,
                                line_height: 1.35,
                                color: summary_color,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .ellipsis(),
                    );
                if let Some(border) = border {
                    item = item.with_border(Border::new(1.0, border));
                }
                list = list.child(item);
                if let Some(parsed) = parsed.as_deref() {
                    if let Some(block) =
                        test_results_failing_preview(self.ctx, artifact, parsed, !inline)
                    {
                        if inline {
                            inline_failures.push(block);
                        } else {
                            list = list.child(block);
                        }
                    }
                }
                continue;
            }
            let mut item_style = LayoutStyle::row()
                .padding(Edges::xy(6.0, 4.0))
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .clip();
            item_style = if inline {
                item_style.max_w_full().shrink(1.0)
            } else {
                item_style.w_full().shrink(0.0)
            };
            let mut item = Element::row(Role::Button)
                .with_test_id(&id)
                .with_label(artifact.title.as_str())
                .with_tooltip(format!("{kind}: {}", artifact.title))
                .with_action(InspectorAction::ShowArtifact(artifact.id.clone()).into())
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .with_radius(6.0)
                .with_style(item_style)
                .child(Element::icon(artifact_display_icon(artifact), fg, 12.0))
                .child(label(artifact.title.as_str(), 11.0, FontWeight::Regular, fg).ellipsis());
            if hovered {
                item = item.with_background(tokens.bg_selected);
            } else if inline {
                item = item
                    .with_background(tokens.bg_elevated)
                    .with_border(Border::new(1.0, tokens.border_medium));
            }
            list = list.child(item);
        }
        if inline {
            if inline_failures.is_empty() {
                Some(list)
            } else {
                Some(
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .grow(1.0)
                                .shrink(1.0)
                                .min_w(0.0)
                                .gap(4.0),
                        )
                        .child(list)
                        .children(inline_failures),
                )
            }
        } else {
            Some(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().shrink(0.0))
                    .child(divider(tokens))
                    .child(list),
            )
        }
    }

    fn result_artifact(&self, sub: &OrchTask) -> Option<&'a OrchArtifact> {
        let mut made: Vec<&OrchArtifact> = self
            .ctx
            .state
            .artifacts
            .iter()
            .filter(|artifact| artifact.task_id == sub.id)
            .collect();
        made.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        pick_result_artifact(&made)
    }

    fn open(&self, sub: &OrchTask) -> UiAction {
        match self.result_artifact(sub) {
            Some(artifact) => InspectorAction::ShowArtifact(artifact.id.clone()).into(),
            None => UiAction::OpenThreadCard(sub.id.clone()),
        }
    }

    fn open_button(&self, sub: &OrchTask, visible: bool) -> Element {
        let tokens = self.ctx.tokens;
        let id = format!("results-open-{}", sub.id);
        let hovered = self.ctx.is_hovered(&id);
        let btn = Element::row(Role::Button)
            .with_test_id(&id)
            .with_label(format!("Open {}", self.name(sub)))
            .with_tooltip("Open full screen")
            .with_action(self.open(sub))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(6.0)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface.with_alpha(0.82)
            })
            .with_style(
                LayoutStyle::row()
                    .w(22.0)
                    .h(22.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                IconKind::Maximize2,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
                11.0,
            ));
        let target_op = if visible { 1.0 } else { 0.0 };
        let op_key = format!("results-open-op:{}", sub.id);
        let op = self.ctx.ui.motion.value(&op_key, target_op);
        btn.with_motion(op_key, target_op, target_op, 100, Ease::Out)
            .with_effects(op, 0.0, 0.0)
    }

    fn describe(&self, sub: &OrchTask) -> String {
        match subthread_state(sub) {
            SubthreadState::Failed => match sub.error.as_deref().filter(|e| !e.is_empty()) {
                Some(error) => format!("Failed: {error}"),
                None => "Failed".to_string(),
            },
            SubthreadState::Stopped => "Stopped before it finished.".to_string(),
            SubthreadState::Asking => "Waiting for your answer on its own card.".to_string(),
            SubthreadState::Updating => self
                .ctx
                .state
                .live_activity
                .get(&sub.id)
                .or(sub.current_activity.as_ref())
                .filter(|activity| !activity.is_empty())
                .map_or_else(|| "Working on it".to_string(), Clone::clone),
            SubthreadState::Ready => self
                .decision
                .options
                .iter()
                .find(|option| option.id == sub.id)
                .and_then(|option| option.description.clone())
                .filter(|description| !description.is_empty())
                .unwrap_or_else(|| summary_line(&sub.latest_summary)),
        }
    }

    fn tag(&self, sub: &OrchTask) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let recommended = self
            .decision
            .options
            .iter()
            .any(|option| option.id == sub.id && option.recommended);
        match subthread_state(sub) {
            SubthreadState::Updating => Some(
                Element::row(Role::Badge)
                    .with_label("Updating")
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(7.0, 2.0))
                            .gap(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(999.0)
                    .child(Element::icon(IconKind::Loader2, tokens.text_muted, 10.0))
                    .child(label("Updating", 10.0, FontWeight::Medium, tokens.text_muted)),
            ),
            SubthreadState::Asking => Some(badge("Has a question", Tone::Warning, tokens)),
            SubthreadState::Ready if recommended => {
                Some(badge("Recommended", Tone::Accent, tokens))
            }
            _ => None,
        }
    }

    fn checkbox(&self, checked: bool) -> Element {
        let tokens = self.ctx.tokens;
        let mut mark = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(13.0)
                    .h(13.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(3.0);
        if checked {
            mark = mark
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Check, tokens.text_on_accent, 9.0));
        } else {
            let fill = match tokens.theme {
                ThemeMode::Dark => Color::WHITE,
                ThemeMode::Light => Color::WHITE,
            };
            mark = mark
                .with_background(fill)
                .with_border(Border::new(1.0, tokens.border_strong));
        }
        mark
    }

    fn tile_link(&self, id: &str, text: &str, act: ResultsAction) -> Element {
        let tokens = self.ctx.tokens;
        let hovered = self.ctx.is_hovered(id);
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text)
            .with_action(action(act))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
            .child(label(
                text,
                10.0,
                FontWeight::Regular,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            ))
    }

    fn tile(&self, sub: &OrchTask, picture_h: f32) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let state = subthread_state(sub);
        let ready = state == SubthreadState::Ready;
        let checked = self.picked.iter().any(|picked| picked.id == sub.id);
        let name = self.name(sub);
        let described = self.describe(sub);
        let main_id = format!("results-pick-{}", sub.id);
        let open_id = format!("results-open-{}", sub.id);
        let open_visible = ctx.is_hovered(&main_id)
            || ctx.is_hovered(&open_id)
            || ctx.is_focused(&main_id)
            || ctx.is_focused(&open_id);

        let mut picture = super::result_picture(ctx, &sub.id, self.result_artifact(sub), picture_h);
        if let Some(tag) = self.tag(sub) {
            picture = picture.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::tl(8.0, 8.0)))
                    .child(tag),
            );
        }
        picture = picture.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::tr(6.0, 6.0)))
                .child(self.open_button(sub, open_visible)),
        );

        let mut title = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(7.0)
                .min_w(0.0)
                .shrink(0.0),
        );
        if ready {
            title = title.child(self.checkbox(checked));
        }
        title = title.child(label(name, 12.0, FontWeight::SemiBold, tokens.text_strong).ellipsis());
        let mut text = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(9.0, 11.0, 10.0, 11.0))
                    .gap(3.0)
                    .shrink(0.0),
            )
            .child(title)
            .child(Element::text(
                described.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.4,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            ));
        if !matches!(state, SubthreadState::Failed | SubthreadState::Stopped) {
            if let Some((badge, _, _)) = task_classification_badge(ctx, sub, BadgeSize::Compact) {
                text = text.child(badge);
            }
        }

        let mut main = Element::column(Role::Region)
            .with_test_id(main_id.as_str())
            .with_label(format!("{name}. {described}"))
            .with_style(LayoutStyle::column().w_full().grow(1.0).shrink(0.0))
            .child(picture)
            .child(text);
        if ready {
            main = main
                .with_role(Role::Switch)
                .with_body_tracking()
                .with_checked(Some(checked))
                .with_focusable(true)
                .with_disabled(self.busy)
                .with_cursor(CursorKind::Pointer)
                .with_action(action(ResultsAction::Toggle {
                    decision_id: self.decision.id.clone(),
                    task_id: sub.id.clone(),
                }));
        }

        let mut tile = Element::column(Role::ListItem)
            .with_style(
                LayoutStyle::column()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink(0.0)
                    .clip(),
            )
            .with_background(tokens.bg_elevated)
            .with_radius(8.0)
            .with_border(Border::new(
                1.0,
                if checked {
                    tokens.accent_color
                } else {
                    tokens.border_subtle
                },
            ))
            .child(main);
        if checked {
            tile = tile.with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 0.0,
                spread: 1.0,
                color: tokens.accent_color,
            });
        }

        if matches!(state, SubthreadState::Failed | SubthreadState::Stopped) {
            let retry = if state == SubthreadState::Failed {
                "Retry"
            } else {
                "Resume"
            };
            let resume_id = format!("results-resume-{}", sub.id);
            let remove_id = format!("results-remove-{}", sub.id);
            let links = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::new(0.0, 11.0, 10.0, 11.0))
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(self.tile_link(
                    &resume_id,
                    retry,
                    ResultsAction::Resume {
                        task_id: sub.id.clone(),
                    },
                ))
                .child(label("·", 10.0, FontWeight::Regular, tokens.text_muted))
                .child(self.tile_link(
                    &remove_id,
                    "Remove",
                    ResultsAction::Remove {
                        task_id: sub.id.clone(),
                    },
                ));
            tile = tile.child(links);
        }

        if let Some(files) = self.files(&sub.id, &format!("Files from {name}"), false) {
            tile = tile.child(files);
        }
        tile
    }

    fn grid(&self) -> Element {
        let columns = ((self.inner_w + 12.0) / 242.0).floor().max(1.0) as usize;
        let tile_w = ((self.inner_w - 12.0 * (columns.saturating_sub(1)) as f32) / columns as f32)
            .max(120.0);
        let picture_h = ((tile_w - 2.0).max(118.0) * 9.0 / 16.0).floor();
        let mut grid = Element::column(Role::List)
            .with_label("Results")
            .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0));
        for chunk in self.subs.chunks(columns) {
            let mut line = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(12.0).shrink(0.0));
            for sub in chunk {
                line = line.child(self.tile(sub, picture_h));
            }
            for _ in chunk.len()..columns {
                line = line.child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(0.0).grow(1.0)),
                );
            }
            grid = grid.child(line);
        }
        grid
    }

    fn compare_facts(&self, sub: &OrchTask, side: usize, rows: &[CompareFactRow]) -> Element {
        let tokens = self.ctx.tokens;
        let mut list = Element::column(Role::List)
            .with_test_id(format!("results-compare-facts-{}", sub.id))
            .with_label(format!("Facts for {}", self.name(sub)))
            .with_style(LayoutStyle::column().w_full().gap(3.0).shrink(0.0));
        for fact in rows {
            let value = &fact.values[side];
            let mut key = label(fact.label, 11.0, FontWeight::Regular, tokens.text_muted);
            key.style.width = Dim::Px(56.0);
            key.style.flex_shrink = 0.0;
            let mut val = label(value.as_str(), 11.0, FontWeight::Regular, tokens.text_muted)
                .ellipsis();
            val.style.flex_grow = 1.0;
            val.style.min_width = Dim::Px(0.0);
            let mut row = Element::row(Role::ListItem)
                .with_test_id(format!("results-compare-fact-{}-{}", sub.id, fact.key))
                .with_label(format!("{}: {}", fact.label, value))
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .h(16.0)
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0)
                        .clip(),
                )
                .child(key)
                .child(val);
            if value != "—" {
                row = row.with_tooltip(format!("{}: {}", fact.label, value));
            }
            list = list.child(row);
        }
        list
    }

    fn compared(&self, pair: [&OrchTask; 2]) -> Element {
        let state = self.ctx.state;
        let tokens = self.ctx.tokens;
        let models = state.features.settings.models.as_ref();
        let runs = [state.card_run(&pair[0].id), state.card_run(&pair[1].id)];
        let cards = state.deck_cards();
        let has_card = |id: &str| cards.iter().any(|card| card.task_id == id);
        let artifact_count = |id: &str| state.artifacts.iter().filter(|a| a.task_id == id).count();
        let fact_rows = build_compare_fact_rows([
            CompareFactInput {
                task: pair[0],
                has_card: has_card(&pair[0].id),
                model_label: format_task_routing_badge(pair[0], models),
                now_ms: state.now_ms,
                diff: state.task_diffs.get(&pair[0].id),
                run: runs[0].as_deref(),
                artifact_count: artifact_count(&pair[0].id),
            },
            CompareFactInput {
                task: pair[1],
                has_card: has_card(&pair[1].id),
                model_label: format_task_routing_badge(pair[1], models),
                now_ms: state.now_ms,
                diff: state.task_diffs.get(&pair[1].id),
                run: runs[1].as_deref(),
                artifact_count: artifact_count(&pair[1].id),
            },
        ]);
        let mut line = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(12.0).shrink(0.0));
        for (side, sub) in pair.into_iter().enumerate() {
            let name = self.name(sub);
            let mut title = label(name, 12.0, FontWeight::SemiBold, tokens.text_strong).ellipsis();
            title.style.height = Dim::Px(18.0);
            let mut tile = Element::column(Role::Region)
                .with_label(name)
                .with_style(
                    LayoutStyle::column()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .p(12.0)
                        .gap(8.0)
                        .shrink(0.0)
                        .clip(),
                )
                .with_background(tokens.bg_elevated)
                .with_radius(8.0)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .child(title)
                .child(self.compare_facts(sub, side, &fact_rows))
                .children(
                    self.result_artifact(sub)
                        .filter(|a| {
                            roger_state::logic::threads::thumbnails::artifact_thumbnail_source(a)
                                .is_some()
                        })
                        .map(|a| {
                            super::result_picture(self.ctx, &sub.id, Some(a), 140.0)
                                .with_radius(6.0)
                        }),
                )
                .child(markdown(
                    self.ctx,
                    &format!("result-{}", sub.id),
                    &sub.latest_summary,
                    Some(&sub.id),
                ))
                .child(crate::features::status_chips::status_linked_text(
                    self.ctx,
                    &sub.id,
                    &self.describe(sub),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.text_secondary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                    false,
                ))
                .child(hstack(0.0).child(self.open_button(sub, true)));
            if let Some(files) = self.files(&sub.id, &format!("Files from {name}"), false) {
                tile = tile.child(files);
            }
            line = line.child(tile);
        }
        line
    }

    fn working(&self) -> Element {
        let tokens = self.ctx.tokens;
        let activity = self
            .ctx
            .state
            .live_activity
            .get(&self.task.id)
            .map_or("Updating this card", String::as_str);
        Element::row(Role::Status)
            .with_test_id("results-working")
            .with_label(activity)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(Element::icon(IconKind::Loader2, tokens.text_secondary, 11.0))
            .child(label(activity, 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis())
    }

    fn note(&self) -> Element {
        let field = note_field(&self.decision.id);
        let draft = decision_draft_key(&self.decision.id);
        let title = if self.decision.title.is_empty() {
            &self.task.title
        } else {
            &self.decision.title
        };
        let note = box_composer(
            self.ctx,
            &Composer {
                field: &field,
                draft: &draft,
                value: self.ctx.state.decision_note(&self.decision.id),
                placeholder: "Add a note, ask for a plan or change, or ask for more versions",
                lines: 1..=8,
                submit: action(ResultsAction::SendNote {
                    decision_id: self.decision.id.clone(),
                }),
                send_label: "Send note",
                stop: None,
                catch_all: true,
            },
        );
        Element::column(Role::Region)
            .with_label(format!("Note on {title}"))
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(note)
    }

    fn confirm(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let decision_id = || self.decision.id.clone();
        Element::column(Role::Dialog)
            .with_test_id("results-confirm")
            .with_label("Close without picking?")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .px(22.0)
                    .py(12.0)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                "Close without picking?",
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(prose(
                "Keep all results in History, or delete this thread and its sub-threads, with their artifacts, worktrees and branches, for good.",
                12.0,
                FontWeight::Regular,
                tokens.text_secondary,
            ))
            .child({
                let mut actions = split_wrapping_row(8.0)
                    .child(
                        CardButton::new(
                            "results-delete",
                            "Delete everything",
                            action(ResultsAction::DeleteEverything {
                                decision_id: decision_id(),
                            }),
                        )
                        .variant(ButtonVariant::Danger)
                        .enabled(!self.busy)
                        .build(ctx),
                    )
                    .child(
                        wrapping_row(8.0)
                            .child(
                                CardButton::new(
                                    "results-cancel-close",
                                    "Cancel",
                                    action(ResultsAction::ConfirmClose {
                                        decision_id: decision_id(),
                                        confirming: false,
                                    }),
                                )
                                .variant(ButtonVariant::Ghost)
                                .build(ctx),
                            )
                            .child(
                                CardButton::new(
                                    "results-close-keep",
                                    "Close, keep results",
                                    action(ResultsAction::CloseKeep {
                                        decision_id: decision_id(),
                                    }),
                                )
                                .variant(ButtonVariant::Primary)
                                .enabled(!self.busy)
                                .build(ctx),
                            ),
                    );
                actions.style.flex_shrink = 0.0;
                actions
            })
            .on_escape(action(ResultsAction::ConfirmClose {
                decision_id: decision_id(),
                confirming: false,
            }))
    }

    fn footer(&self, pair: Option<[&OrchTask; 2]>) -> Element {
        let ctx = self.ctx;
        let decision_id = || self.decision.id.clone();
        let (close, close_w) = CardButton::new(
            "results-close",
            "Close",
            action(ResultsAction::ConfirmClose {
                decision_id: decision_id(),
                confirming: true,
            }),
        )
        .variant(ButtonVariant::Ghost)
        .kbd("⌘2")
        .enabled(!self.busy)
        .build_measured(ctx);
        let close =
            close.with_tooltip("Close without picking, then keep or delete the results");

        let mut actions = Vec::new();
        match pair {
            Some(pair) => {
                for sub in pair {
                    let id = format!("results-continue-{}", sub.id);
                    actions.push(
                        CardButton::new(
                            &id,
                            format!("Continue with {}", button_name(self.name(sub))),
                            action(ResultsAction::Continue {
                                decision_id: decision_id(),
                                picked_ids: vec![sub.id.clone()],
                            }),
                        )
                        .enabled(!self.locked)
                        .build_measured(ctx),
                    );
                }
            }
            None => {
                let compare = match self.picked_names().as_slice() {
                    [a, b] => format!("Compare {} and {}", button_name(a), button_name(b)),
                    _ => "Tick two to compare".to_string(),
                };
                actions.push(
                    CardButton::new(
                        "results-compare",
                        compare,
                        action(ResultsAction::Compare {
                            decision_id: decision_id(),
                            comparing: true,
                        }),
                    )
                    .icon(IconKind::Columns2)
                    .enabled(self.picked.len() == 2)
                    .build_measured(ctx),
                );
            }
        }
        if !ctx.state.projects.is_empty() {
            let (repo, width) = CardButton::new(
                "results-repo",
                "Action in repo…",
                UiAction::Ui(UiCommand::TogglePopover {
                    id: REPO_MENU.to_string(),
                    anchor: AnchorTo::Node("results-repo".to_string()),
                }),
            )
            .icon(IconKind::FolderGit2)
            .enabled(!self.locked)
            .build_measured(ctx);
            actions.push((
                repo.with_tooltip("Start a linked Plan thread in a repository"),
                width,
            ));
        }
        let plan = if pair.is_some() {
            "Plan with both".to_string()
        } else {
            plan_label(&self.picked_names())
        };
        let (plan, width) = CardButton::new(
            "results-plan",
            plan,
            action(ResultsAction::Plan {
                decision_id: decision_id(),
                picked_ids: self.picked_ids(),
            }),
        )
        .icon(IconKind::FileText)
        .enabled(!self.locked && !self.subs.is_empty())
        .build_measured(ctx);
        actions.push((
            plan.with_tooltip("Draft a Plan Card from the selected results before building"),
            width,
        ));
        let go = if pair.is_some() {
            "Continue with both".to_string()
        } else {
            continue_label(&self.picked_names())
        };
        actions.push(
            CardButton::new(
                "results-continue",
                go,
                action(ResultsAction::Continue {
                    decision_id: decision_id(),
                    picked_ids: self.picked_ids(),
                }),
            )
            .variant(ButtonVariant::Primary)
            .kbd("⌘1")
            .enabled(!self.locked && !self.picked.is_empty())
            .build_measured(ctx),
        );

        let line = || {
            Element::row(Role::Region).with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(6.0)
                    .shrink(0.0),
            )
        };
        let actions_w =
            actions.iter().map(|(_, width)| width).sum::<f32>() + 6.0 * (actions.len() - 1) as f32;
        if close_w + 10.0 + actions_w <= self.inner_w {
            let buttons = actions.into_iter().map(|(button, _)| button);
            return Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(22.0, 11.0))
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .gap(10.0)
                        .shrink(0.0),
                )
                .child(close)
                .child(line().children(buttons));
        }

        let mut lines = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
        let mut current = line();
        let mut used = 0.0;
        for (button, width) in actions {
            if used > 0.0 && used + width > self.inner_w {
                lines = lines.child(std::mem::replace(&mut current, line()));
                used = 0.0;
            }
            used += width + 6.0;
            current = current.child(button);
        }
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 11.0))
                    .gap(10.0)
                    .shrink(0.0),
            )
            .child(line().child(close))
            .child(lines.child(current))
    }

    fn repo_menu(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let placement = Placement {
            side: Side::Top,
            align: Align::End,
            offset: 6.0,
        };
        popover(self.ctx.ui, REPO_MENU, placement, tokens, || {
            let mut list = scroll_area(self.ctx.ui, "results-repo-list", tokens).with_style(
                LayoutStyle::column()
                    .w(200.0)
                    .padding(Edges::all(4.0))
                    .gap(2.0)
                    .clip(),
            );
            list.style.max_height = Dim::Px(220.0);
            for project in &self.ctx.state.projects {
                let id = format!("results-repo-{}", project.id);
                let hovered = self.ctx.is_hovered(&id);
                let focused = self.ctx.is_focused(&id);
                let dot_color =
                    Color::parse_css(&project.color).unwrap_or(tokens.accent_color);
                let mut item = Element::row(Role::MenuItem)
                    .with_test_id(&id)
                    .with_label(project.name.as_str())
                    .with_action(action(ResultsAction::PlanInRepo {
                        decision_id: self.decision.id.clone(),
                        project_id: project.id.clone(),
                    }))
                    .with_focusable(true)
                    .with_focused(focused)
                    .with_cursor(CursorKind::Pointer)
                    .with_radius(6.0)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::xy(8.0, 6.0))
                            .gap(8.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(8.0).h(8.0).shrink(0.0))
                            .with_background(dot_color)
                            .with_radius(4.0),
                    )
                    .child(
                        label(
                            project.name.as_str(),
                            11.0,
                            FontWeight::Regular,
                            if hovered {
                                tokens.text_strong
                            } else {
                                tokens.text_primary
                            },
                        )
                        .ellipsis(),
                    );
                if hovered || focused {
                    item = item.with_background(tokens.bg_surface_hover);
                }
                list = list.child(item);
            }
            list.with_role(Role::Menu)
                .with_label("Choose target repository")
        })
    }
}

fn results_head(ctx: &RenderCtx<'_>, right: Element) -> Element {
    let tokens = ctx.tokens;
    let kind = hstack(6.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.accent_text)
                .with_radius(3.0),
        )
        .child(
            label("Results", 11.0, FontWeight::SemiBold, tokens.accent_text)
                .with_letter_spacing_em(0.02),
        );
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .padding(Edges::xy(22.0, 6.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(kind)
        .child(spacer())
        .child(right)
}

pub fn build_results_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    _active_idx: usize,
    _total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let (Some(decision), Some(task)) = (decision, ctx.state.task_by_id(&card.task_id)) else {
        return base;
    };
    let pair = ctx.state.compared_results(decision);
    let inner_w = deck_card_inner_width(ctx, true, pair.is_some());
    let subs = ctx.state.result_subthreads(&task.id);
    let results = Results {
        ctx,
        decision,
        task,
        names: short_subthread_names(&subs),
        subs,
        picked: ctx.state.picked_results(decision),
        busy: ctx.state.results_busy(decision),
        locked: ctx.state.results_locked(decision),
        inner_w,
    };

    let counts = match pair {
        Some(_) => CardButton::new(
            "results-back",
            format!("Back to all {}", results.subs.len()),
            action(ResultsAction::Compare {
                decision_id: decision.id.clone(),
                comparing: false,
            }),
        )
        .variant(ButtonVariant::Ghost)
        .icon(IconKind::ArrowLeft)
        .build(ctx),
        None => label(
            describe_result_counts(&results.subs),
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        )
        .with_test_id("results-counts"),
    };

    let (catch_up_btn, _) = super::catch_up_head_button(ctx, &task.id);
    let head_right = hstack(10.0).child(catch_up_btn).child(counts);

    let mut content = scroll_scope(body(ctx, "results-body"), ctx.ui, card.id.as_str())
        .children(super::catch_up_block(ctx, card));
    match pair {
        Some(pair) => content = content.child(results.compared(pair)),
        None => {
            let title = if decision.title.is_empty() {
                &task.title
            } else {
                &decision.title
            };
            let title_el = Element::text(
                title,
                TextStyle {
                    font: FontKind::Sans,
                    size: 16.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading);
            let mut intro = Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                .child(title_el);
            if let Some(files) = results.files(&task.id, "Files from this thread", true) {
                intro = intro.child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .align(Align::Center)
                                .gap(10.0)
                                .min_w(0.0)
                                .shrink(0.0),
                        )
                        .child(
                            label(
                                "From this thread",
                                11.0,
                                FontWeight::SemiBold,
                                tokens.text_muted,
                            )
                            .with_style(LayoutStyle::default().shrink(0.0)),
                        )
                        .child(files),
                );
            }
            if !decision.summary.trim().is_empty() {
                intro = intro.child(markdown(
                    ctx,
                    &format!("results-{}", decision.id),
                    &decision.summary,
                    Some(&task.id),
                ));
            } else if !decision.question.is_empty() {
                intro = intro.child(crate::features::status_chips::status_linked_text(
                    ctx,
                    &task.id,
                    &decision.question,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.5,
                        color: tokens.text_secondary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                    false,
                ));
            }
            content = content.child(intro).child(results.grid());
        }
    }
    if task.status == roger_protocol::OrchTaskStatus::Running {
        content = content.child(results.working());
    }
    content = content.child(results.note());

    let confirming = ctx
        .state
        .features
        .cards
        .results
        .confirming
        .contains(&decision.id);
    base.with_label("Results card")
        .child(results_head(ctx, head_right))
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens))
        .child(if confirming {
            results.confirm()
        } else {
            results.footer(pair)
        })
        .children(results.repo_menu())
}
