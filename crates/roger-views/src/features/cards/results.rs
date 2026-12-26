use super::shell::{body, footer, head, heading, markdown, prose, row, CardButton};
use crate::features::composer::{composer, icon_button, Composer};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, ArtifactsAction, Border, CardsAction, FontWeight, IconKind, InspectorTab,
    ResultsAction, Role, UiAction, UiCommand,
};
use roger_kit::{badge, button, divider, hstack, label, menu, ButtonVariant, MenuItem, Tone};
use roger_layout::{Align, Element, LayoutStyle, Placement};
use roger_protocol::{OrchArtifact, OrchDecision, OrchTask};
use roger_state::features::cards::decision_draft_key;
use roger_state::fields::note_field;
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::threads::artifacts::list_thread_files;
use roger_state::logic::threads::subthreads::{
    button_name, continue_label, describe_result_counts, pick_result_artifact, plan_label,
    short_subthread_names, subthread_state, summary_line, SubthreadState,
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

    fn files(&self, task_id: &str, heading: &str) -> Option<Element> {
        let state = self.ctx.state;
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
        let mut list = Element::column(Role::List)
            .with_label(heading)
            .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0));
        for artifact in files {
            let id = format!("results-file-{}", artifact.id);
            list = list.child(hstack(0.0).child(button(
                &id,
                artifact.title.as_str(),
                ButtonVariant::Ghost,
                Some(IconKind::FileText),
                ArtifactsAction::Open(artifact.id.clone()).into(),
                self.ctx.is_hovered(&id),
                self.ctx.is_focused(&id),
                self.ctx.tokens,
            )));
        }
        Some(list)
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
            Some(artifact) => ArtifactsAction::Open(artifact.id.clone()).into(),
            None => UiAction::OpenInspector {
                task_id: sub.id.clone(),
                tab: InspectorTab::Activity,
            },
        }
    }

    fn open_button(&self, sub: &OrchTask) -> Element {
        icon_button(
            self.ctx,
            &format!("results-open-{}", sub.id),
            &format!("Open {}", self.name(sub)),
            IconKind::ExternalLink,
            24.0,
            self.open(sub),
        )
        .with_tooltip("Open full screen")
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
            SubthreadState::Updating => Some(badge("Updating", Tone::Muted, tokens)),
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
                    .w(14.0)
                    .h(14.0)
                    .align(Align::Center)
                    .justify(roger_layout::Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(4.0)
            .with_border(Border::new(1.0, tokens.border_medium));
        if checked {
            mark = mark
                .with_background(tokens.accent_color)
                .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0));
        }
        mark
    }

    fn tile(&self, sub: &OrchTask) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let state = subthread_state(sub);
        let ready = state == SubthreadState::Ready;
        let checked = self.picked.iter().any(|picked| picked.id == sub.id);
        let name = self.name(sub);
        let described = self.describe(sub);

        let shown = self.result_artifact(sub).map_or_else(
            || "No result".to_string(),
            |artifact| artifact.title.clone(),
        );
        let picture = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .h(72.0)
                    .p(10.0)
                    .align(Align::Center)
                    .justify(roger_layout::Justify::Center)
                    .shrink(0.0)
                    .clip(),
            )
            .with_background(tokens.bg_surface)
            .child(prose(shown, 12.0, FontWeight::Regular, tokens.text_muted));
        let mut title = row();
        if ready {
            title = title.child(self.checkbox(checked));
        }
        title = title.child(label(name, 13.0, FontWeight::SemiBold, tokens.text_strong));
        let mut text = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().p(10.0).gap(6.0).shrink(0.0))
            .child(title)
            .child(prose(
                described.clone(),
                12.0,
                FontWeight::Regular,
                tokens.text_secondary,
            ));
        let model =
            format_task_model_label(&sub.model, ctx.state.features.settings.models.as_ref());
        if !model.is_empty() && !matches!(state, SubthreadState::Failed | SubthreadState::Stopped) {
            text = text.child(label(model, 11.0, FontWeight::Regular, tokens.text_muted));
        }

        let main_id = format!("results-pick-{}", sub.id);
        let mut main = Element::column(Role::Region)
            .with_test_id(main_id.as_str())
            .with_label(format!("{name}. {described}"))
            .with_style(LayoutStyle::column().w_full().grow(1.0).shrink(0.0))
            .child(picture)
            .child(text);
        if ready {
            main = main
                .with_role(Role::Switch)
                .with_checked(Some(checked))
                .with_focusable(true)
                .with_disabled(self.busy)
                .with_cursor(roger_core::CursorKind::Pointer)
                .with_action(action(ResultsAction::Toggle {
                    decision_id: self.decision.id.clone(),
                    task_id: sub.id.clone(),
                }));
        }

        let mut tools = row().with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .px(10.0)
                .py(6.0)
                .shrink(0.0),
        );
        if let Some(tag) = self.tag(sub) {
            tools = tools.child(tag);
        }
        tools = tools.child(roger_kit::spacer());
        if matches!(state, SubthreadState::Failed | SubthreadState::Stopped) {
            let retry = if state == SubthreadState::Failed {
                "Retry"
            } else {
                "Resume"
            };
            let resume_id = format!("results-resume-{}", sub.id);
            let remove_id = format!("results-remove-{}", sub.id);
            tools = tools
                .child(
                    CardButton::new(
                        &resume_id,
                        retry,
                        action(ResultsAction::Resume {
                            task_id: sub.id.clone(),
                        }),
                    )
                    .variant(ButtonVariant::Ghost)
                    .build(ctx),
                )
                .child(
                    CardButton::new(
                        &remove_id,
                        "Remove",
                        action(ResultsAction::Remove {
                            task_id: sub.id.clone(),
                        }),
                    )
                    .variant(ButtonVariant::Ghost)
                    .build(ctx),
                );
        }
        tools = tools.child(self.open_button(sub));

        let mut tile = Element::column(Role::ListItem)
            .with_style(
                LayoutStyle::column()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink(0.0)
                    .p(if checked { 2.0 } else { 1.0 })
                    .clip(),
            )
            .with_background(tokens.bg_elevated)
            .with_radius(10.0)
            .with_border(if checked {
                Border::new(2.0, tokens.accent_color)
            } else {
                Border::new(1.0, tokens.border_subtle)
            })
            .child(main)
            .child(tools);
        if let Some(files) = self.files(&sub.id, &format!("Files from {name}")) {
            tile = tile.child(files);
        }
        tile
    }

    fn grid(&self) -> Element {
        let columns = if self.ctx.viewport.width < 900.0 {
            2
        } else {
            3
        };
        let mut grid = Element::column(Role::List)
            .with_label("Results")
            .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0));
        for chunk in self.subs.chunks(columns) {
            let mut line = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(12.0).shrink(0.0));
            for sub in chunk {
                line = line.child(self.tile(sub));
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

    fn compared(&self, pair: [&OrchTask; 2]) -> Element {
        let tokens = self.ctx.tokens;
        let mut line = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(12.0).shrink(0.0));
        for sub in pair {
            let name = self.name(sub);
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
                .with_radius(10.0)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .child(markdown(
                    self.ctx,
                    &format!("result-{}", sub.id),
                    &sub.latest_summary,
                    Some(&sub.id),
                ))
                .child(label(name, 13.0, FontWeight::SemiBold, tokens.text_strong))
                .child(prose(
                    self.describe(sub),
                    12.0,
                    FontWeight::Regular,
                    tokens.text_secondary,
                ))
                .child(hstack(0.0).child(self.open_button(sub)));
            if let Some(files) = self.files(&sub.id, &format!("Files from {name}")) {
                tile = tile.child(files);
            }
            line = line.child(tile);
        }
        line
    }

    fn working(&self) -> Element {
        let activity = self
            .ctx
            .state
            .live_activity
            .get(&self.task.id)
            .map_or("Updating this card", String::as_str);
        label(
            activity,
            12.0,
            FontWeight::Regular,
            self.ctx.tokens.text_muted,
        )
        .with_test_id("results-working")
    }

    fn note(&self) -> Element {
        let field = note_field(&self.decision.id);
        let draft = decision_draft_key(&self.decision.id);
        let title = if self.decision.title.is_empty() {
            &self.task.title
        } else {
            &self.decision.title
        };
        let note = composer(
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
            .child(
                row()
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
                    .child(roger_kit::spacer())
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
            )
            .on_escape(action(ResultsAction::ConfirmClose {
                decision_id: decision_id(),
                confirming: false,
            }))
    }

    fn footer(&self, pair: Option<[&OrchTask; 2]>) -> Element {
        let ctx = self.ctx;
        let decision_id = || self.decision.id.clone();
        let close = CardButton::new(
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
        .build(ctx)
        .with_tooltip("Close without picking, then keep or delete the results");

        let mut right = Vec::new();
        let mut singles = None;
        match pair {
            Some(pair) => {
                let mut buttons = Vec::new();
                for sub in pair {
                    let id = format!("results-continue-{}", sub.id);
                    buttons.push(
                        CardButton::new(
                            &id,
                            format!("Continue with {}", button_name(self.name(sub))),
                            action(ResultsAction::Continue {
                                decision_id: decision_id(),
                                picked_ids: vec![sub.id.clone()],
                            }),
                        )
                        .enabled(!self.locked)
                        .build(ctx),
                    );
                }
                singles = Some(footer(Vec::new(), buttons));
            }
            None => {
                let compare = match self.picked_names().as_slice() {
                    [a, b] => format!("Compare {} and {}", button_name(a), button_name(b)),
                    _ => "Tick two to compare".to_string(),
                };
                right.push(
                    CardButton::new(
                        "results-compare",
                        compare,
                        action(ResultsAction::Compare {
                            decision_id: decision_id(),
                            comparing: true,
                        }),
                    )
                    .enabled(self.picked.len() == 2)
                    .build(ctx),
                );
            }
        }
        if !ctx.state.projects.is_empty() {
            right.push(
                CardButton::new(
                    "results-repo",
                    "Action in repo…",
                    UiAction::Ui(UiCommand::TogglePopover {
                        id: REPO_MENU.to_string(),
                        anchor: AnchorTo::Node("results-repo".to_string()),
                    }),
                )
                .icon(IconKind::Folder)
                .enabled(!self.locked)
                .build(ctx)
                .with_tooltip("Start a linked Plan thread in a repository"),
            );
        }
        let plan = if pair.is_some() {
            "Plan with both".to_string()
        } else {
            plan_label(&self.picked_names())
        };
        right.push(
            CardButton::new(
                "results-plan",
                plan,
                action(ResultsAction::Plan {
                    decision_id: decision_id(),
                    picked_ids: self.picked_ids(),
                }),
            )
            .icon(IconKind::FileText)
            .enabled(!self.locked && !self.subs.is_empty())
            .build(ctx)
            .with_tooltip("Draft a Plan Card from the selected results before building"),
        );
        let go = if pair.is_some() {
            "Continue with both".to_string()
        } else {
            continue_label(&self.picked_names())
        };
        right.push(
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
            .build(ctx),
        );
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .children(singles)
            .child(footer(vec![close], right))
    }

    fn repo_menu(&self) -> Option<Element> {
        let items = self
            .ctx
            .state
            .projects
            .iter()
            .map(|project| {
                MenuItem::new(
                    format!("results-repo-{}", project.id),
                    project.name.as_str(),
                    action(ResultsAction::PlanInRepo {
                        decision_id: self.decision.id.clone(),
                        project_id: project.id.clone(),
                    }),
                )
            })
            .collect();
        menu(
            self.ctx.ui,
            REPO_MENU,
            Placement::default(),
            items,
            self.ctx.tokens,
        )
        .map(|menu| menu.with_label("Choose target repository"))
    }
}

pub fn build_results_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let (Some(decision), Some(task)) = (decision, ctx.state.task_by_id(&card.task_id)) else {
        return base;
    };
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
    };
    let pair = ctx.state.compared_results(decision);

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
        .icon(IconKind::ChevronLeft)
        .build(ctx),
        None => label(
            describe_result_counts(&results.subs),
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        )
        .with_test_id("results-counts"),
    };

    let mut content = body(ctx, "results-body");
    match pair {
        Some(pair) => content = content.child(results.compared(pair)),
        None => {
            let title = if decision.title.is_empty() {
                &task.title
            } else {
                &decision.title
            };
            content = content.child(heading(ctx, title));
            if let Some(files) = results.files(&task.id, "Files from this thread") {
                content = content
                    .child(label(
                        "From this thread",
                        11.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    ))
                    .child(files);
            }
            let summary = if decision.summary.trim().is_empty() {
                &decision.question
            } else {
                &decision.summary
            };
            if !summary.is_empty() {
                content = content.child(markdown(
                    ctx,
                    &format!("results-{}", decision.id),
                    summary,
                    Some(&task.id),
                ));
            }
            content = content.child(results.grid());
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
        .child(head(
            ctx,
            "Results",
            tokens.accent_text,
            vec![counts],
            (active_idx, total),
        ))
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
