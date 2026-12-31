use super::head::{compact_head, head_text_style, measure_head_text, meta_sep};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, Color, CursorKind, DockAction, DocumentsAction, Edges, FontKind, FontWeight, IconKind,
    Role, ScrollAxis, TextAlign, TextStyle, UiAction,
};
use roger_kit::{
    button_with_kbd, hstack, label, rich::MarkdownView, scroll_axis, scroll_into_view, spacer,
    split_wrapping_row, wrapping_row, ButtonVariant,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{
    CheckoutFailure, CheckoutState, OrchTask, OrchTaskStatus, SettingsCommand, TaskCommand,
};

pub(super) fn key_hint<'a>(ctx: &RenderCtx<'_>, kbd: Option<&'a str>) -> Option<&'a str> {
    kbd.filter(|_| !ctx.is_compact())
}

pub(super) fn dismiss_action(ctx: &RenderCtx<'_>, card_id: &str) -> UiAction {
    if ctx.is_compact() {
        CardsAction::AskClose(card_id.to_string()).into()
    } else {
        UiAction::DismissDeckCard(card_id.to_string())
    }
}

pub(super) fn close_question(ctx: &RenderCtx<'_>, card_id: &str, detail: &str) -> Option<Element> {
    let asked = ctx.is_compact()
        && ctx.state.features.cards.confirm_close.as_deref() == Some(card_id);
    if !asked {
        return None;
    }
    let tokens = ctx.tokens;
    let keep = UiAction::from(CardsAction::KeepOpen);
    let mut actions = row()
        .child(spacer())
        .child(CardButton::new("deck-close-keep", "Keep it", keep.clone()).build(ctx))
        .child(
            CardButton::new(
                "deck-close-confirm-btn",
                "Close thread",
                UiAction::DismissDeckCard(card_id.to_string()),
            )
            .variant(ButtonVariant::Danger)
            .build(ctx),
        );
    actions.style.flex_shrink = 0.0;
    Some(
        Element::column(Role::Dialog)
            .with_test_id("deck-close-confirm")
            .with_label("Close this thread?")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .px(22.0)
                    .py(12.0)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                "Close this thread?",
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(prose(
                detail,
                12.0,
                FontWeight::Regular,
                tokens.text_secondary,
            ))
            .child(actions)
            .on_escape(keep),
    )
}

pub(super) fn head(
    ctx: &RenderCtx<'_>,
    kind: &str,
    ink: Color,
    details: Vec<Element>,
    position: (usize, usize),
) -> Element {
    head_with_controls(ctx, kind, ink, details, None, position)
}

pub(super) fn head_with_controls(
    ctx: &RenderCtx<'_>,
    kind: &str,
    ink: Color,
    details: Vec<Element>,
    controls: Option<Element>,
    (index, total): (usize, usize),
) -> Element {
    let tokens = ctx.tokens;
    let label_ink = if kind == "Blocked" {
        tokens.text_secondary
    } else {
        ink
    };
    let kind_row = hstack(6.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(ink)
                .with_radius(3.0),
        )
        .child(
            Element::text(
                kind,
                head_text_style(FontKind::Sans, FontWeight::SemiBold, label_ink),
            )
            .with_letter_spacing_em(0.02),
        );
    if ctx.is_compact() {
        let mut details = details.into_iter();
        let lead = std::iter::once(kind_row).chain(details.next()).collect();
        return compact_head(
            ctx,
            "card-head",
            kind,
            lead,
            controls.into_iter().collect(),
            None,
            details.collect(),
        );
    }
    let mut left = Element::row(Role::Region)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(kind_row);
    for detail in details {
        left = left.child(meta_sep(tokens)).child(detail);
    }
    let pos = Element::text(
        format!("{} / {total}", index + 1),
        TextStyle {
            align: TextAlign::Right,
            ..head_text_style(FontKind::Mono, FontWeight::Regular, tokens.text_muted)
        },
    )
    .with_style(LayoutStyle::default().shrink(0.0));
    let right_gap = if kind == "MCP setup" { 14.0 } else { 8.0 };
    let mut right = hstack(right_gap);
    if let Some(controls) = controls {
        right = right.child(controls);
    }
    right = right.child(pos);

    Element::row(Role::Region)
        .with_test_id("card-head")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(spacer())
        .child(right)
}

pub(super) fn body(ctx: &RenderCtx<'_>, id: &str) -> Element {
    roger_kit::scroll_area(ctx.ui, id, ctx.tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .shrink(1.0)
            .min_h(0.0)
            .px(22.0)
            .py(18.0)
            .gap(14.0)
            .clip(),
    )
}

pub(super) fn row() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    )
}

pub(super) fn footer(left: Vec<Element>, right: Vec<Element>) -> Element {
    let mut el = split_wrapping_row(8.0);
    el.style = el.style.padding(Edges::xy(22.0, 10.0)).shrink(0.0);
    if left.is_empty() && !right.is_empty() {
        el.style.justify_content = Justify::End;
    }
    if !left.is_empty() {
        el = el.child(wrapping_row(8.0).children(left));
    }
    if !right.is_empty() {
        el = el.child(wrapping_row(8.0).children(right));
    }
    el
}

pub(super) struct CardButton<'a> {
    pub id: &'a str,
    pub label: String,
    pub variant: ButtonVariant,
    pub icon: Option<IconKind>,
    pub kbd: Option<&'a str>,
    pub action: UiAction,
    pub enabled: bool,
}

impl<'a> CardButton<'a> {
    pub fn new(id: &'a str, label: impl Into<String>, action: impl Into<UiAction>) -> Self {
        Self {
            id,
            label: label.into(),
            variant: ButtonVariant::Secondary,
            icon: None,
            kbd: None,
            action: action.into(),
            enabled: true,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kbd(mut self, kbd: &'a str) -> Self {
        self.kbd = Some(kbd);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn build_measured(self, ctx: &RenderCtx<'_>) -> (Element, f32) {
        let mut width = 22.0
            + measure_head_text(&self.label, FontKind::Sans.normal(), 12.0, FontWeight::Medium);
        if self.icon.is_some() {
            width += 19.0;
        }
        if let Some(kbd) = key_hint(ctx, self.kbd) {
            width +=
                21.0 + measure_head_text(kbd, FontKind::Mono.normal(), 10.0, FontWeight::Medium);
        }
        (self.build(ctx), width)
    }

    pub fn build(self, ctx: &RenderCtx<'_>) -> Element {
        let button = button_with_kbd(
            self.id,
            self.label,
            self.variant,
            self.icon,
            None,
            key_hint(ctx, self.kbd),
            self.action,
            self.enabled && ctx.is_hovered(self.id),
            ctx.is_focused(self.id),
            ctx.tokens,
        )
        .with_disabled(!self.enabled);
        if self.enabled {
            button
        } else {
            button.with_effects(0.5, 0.0, 0.0)
        }
    }
}

pub(super) fn prose(text: impl Into<String>, size: f32, weight: FontWeight, ink: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.45,
            color: ink,
            align: TextAlign::Left,
            wrap: true,
        },
    )
}

pub(super) fn heading(ctx: &RenderCtx<'_>, text: &str) -> Element {
    prose(text, 17.0, FontWeight::SemiBold, ctx.tokens.text_strong).with_role(Role::Heading)
}

pub(super) fn markdown(
    ctx: &RenderCtx<'_>,
    key: &str,
    text: &str,
    task_id: Option<&str>,
) -> Element {
    card_markdown(ctx, key, text, task_id, false)
}

pub(super) fn runnable_markdown(
    ctx: &RenderCtx<'_>,
    key: &str,
    text: &str,
    task_id: Option<&str>,
) -> Element {
    card_markdown(ctx, key, text, task_id, true)
}

fn card_markdown(
    ctx: &RenderCtx<'_>,
    key: &str,
    text: &str,
    task_id: Option<&str>,
    runnable: bool,
) -> Element {
    let view = ctx.state.features.documents.view(key);
    let events = |event| {
        Some(
            DocumentsAction::Event {
                document: key.to_string(),
                task_id: task_id.map(str::to_string),
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let marks = crate::features::status_chips::status_marks(ctx);
    let worker = super::run_block::worker(ctx, task_id);
    let mut markdown = MarkdownView::new(key);
    if runnable {
        markdown.run = super::run_block::options(ctx, worker.as_ref());
    }
    markdown.statuses = Some(&marks);
    markdown.size = 13.0;
    markdown.line_height = 1.5;
    markdown.events = Some(&events);
    markdown.state = Some(&view);
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(markdown.view(text, ctx.tokens))
}

fn checkout_failure_message(reason: CheckoutFailure, message: &str) -> String {
    let trimmed = message.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match reason {
        CheckoutFailure::NoAccess => {
            "GitHub access was denied for this repository.".to_string()
        }
        CheckoutFailure::Unreachable => "Could not reach GitHub to clone.".to_string(),
        CheckoutFailure::DiskFull => "Not enough disk space to clone this repository.".to_string(),
        CheckoutFailure::FolderBlocked => {
            "Target folder already exists and could not be reused.".to_string()
        }
        CheckoutFailure::Stalled => "Clone stalled before finishing.".to_string(),
        CheckoutFailure::Unknown => "Repository checkout failed.".to_string(),
    }
}

pub(super) fn checkout_progress_section(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    if !matches!(task.status, OrchTaskStatus::Queued | OrchTaskStatus::Failed) {
        return None;
    }
    let project_id = task.project_id.as_deref()?;
    let project = ctx.state.projects.iter().find(|p| p.id == project_id)?;
    if project.repos.is_empty() {
        return None;
    }
    let node_id = task
        .node_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .unwrap_or("local");

    let entries: Vec<_> = project
        .repos
        .iter()
        .map(|repo| (repo, ctx.state.repo_checkout_state(&repo.repo_id, node_id)))
        .collect();

    let any_tracked = entries.iter().any(|(_, state)| state.is_some());
    if !any_tracked {
        return None;
    }

    let mut has_failed = false;
    let mut has_no_access = false;
    let mut has_folder_blocked = false;
    let mut primary_failure_message: Option<String> = None;

    for (_, state) in &entries {
        if let Some(CheckoutState::Failed { reason, message }) = state {
            has_failed = true;
            if *reason == CheckoutFailure::NoAccess {
                has_no_access = true;
            }
            if *reason == CheckoutFailure::FolderBlocked {
                has_folder_blocked = true;
            }
            if primary_failure_message.is_none() {
                primary_failure_message = Some(checkout_failure_message(*reason, message));
            }
        }
    }

    if task.status == OrchTaskStatus::Failed && !has_failed {
        return None;
    }

    let tokens = ctx.tokens;
    let mut section = Element::column(Role::Region)
        .with_test_id("thread-checkout-progress")
        .with_label("Repository checkout")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(
            1.0,
            if has_failed {
                tokens.danger
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_md);

    for (repo, state) in entries {
        let fallback_name = if !repo.path.is_empty() {
            repo.path.as_str()
        } else {
            repo.repo_id.as_str()
        };
        let repo_name = repo
            .github_repo
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_name);

        let (status_text, status_color, percent, bar_color) = match state {
            Some(CheckoutState::Ready { .. }) => {
                ("Ready".to_string(), tokens.success, 100u8, tokens.success)
            }
            Some(CheckoutState::Cloning { phase, percent }) => {
                let pct = percent.unwrap_or(0).min(100);
                let phase_clean = phase.trim();
                let text = match (!phase_clean.is_empty(), percent) {
                    (true, Some(p)) => format!("{phase_clean}, {p}%"),
                    (true, None) => phase_clean.to_string(),
                    (false, Some(p)) => format!("Cloning, {p}%"),
                    (false, None) => "Cloning…".to_string(),
                };
                (text, tokens.text_secondary, pct, tokens.accent_color)
            }
            Some(CheckoutState::Failed { reason, message }) => (
                checkout_failure_message(*reason, message),
                tokens.danger,
                0u8,
                tokens.danger,
            ),
            Some(CheckoutState::Missing | CheckoutState::Unknown) | None => (
                "Waiting".to_string(),
                tokens.text_muted,
                0u8,
                tokens.border_medium,
            ),
        };

        let mut header = split_wrapping_row(8.0)
            .child(
                Element::text(
                    repo_name,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )
                .ellipsis(),
            )
            .child(
                label(status_text.clone(), 11.5, FontWeight::Medium, status_color)
                    .ellipsis()
                    .with_test_id(format!("checkout-status-{}", repo.repo_id)),
            );
        header.style.flex_shrink = 0.0;

        let mut bar = Element::row(Role::Status)
            .with_test_id(format!("checkout-progress-{}", repo.repo_id))
            .with_label(format!("{percent}%"))
            .with_style(LayoutStyle::row().w_full().h(4.0).clip().shrink(0.0))
            .with_background(tokens.bg_surface_active)
            .with_radius(2.0);
        if percent > 0 {
            bar = bar.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().h_full().grow(percent as f32))
                    .with_background(bar_color)
                    .with_radius(2.0),
            );
        }
        if percent < 100 {
            bar = bar.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().h_full().grow((100 - percent) as f32)),
            );
        }

        section = section.child(
            Element::column(Role::Region)
                .with_test_id(format!("checkout-repo-{}", repo.repo_id))
                .with_label(format!("{repo_name} — {status_text}"))
                .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
                .child(header)
                .child(bar),
        );
    }

    if has_failed {
        if let Some(error_msg) = primary_failure_message {
            section = section.child(
                prose(error_msg, 12.0, FontWeight::Regular, tokens.danger)
                    .with_test_id("checkout-error-message"),
            );
        }

        let mut actions = Element::row(Role::Region)
            .with_test_id("checkout-failure-actions")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .gap(8.0)
                    .wrapping()
                    .min_w(0.0)
                    .shrink(0.0),
            );

        if has_no_access {
            let signing_in = ctx.state.is_loading(SettingsCommand::SignInTool {
                id: "gh".to_string(),
            });
            actions = actions.child(
                CardButton::new(
                    "checkout-sign-in-gh",
                    if signing_in {
                        "Signing in…"
                    } else {
                        "Sign in on this Mac"
                    },
                    UiAction::run(SettingsCommand::SignInTool {
                        id: "gh".to_string(),
                    }),
                )
                .variant(ButtonVariant::Primary)
                .enabled(!signing_in)
                .build(ctx),
            );
        }

        let (retry_action, retry_loading): (UiAction, bool) = if task.status == OrchTaskStatus::Queued {
            (
                DockAction::StartNow(task.id.clone()).into(),
                ctx.state.is_loading(TaskCommand::StartNow {
                    task_id: task.id.clone(),
                }),
            )
        } else {
            (
                DockAction::Resume(task.id.clone()).into(),
                ctx.state.is_loading(TaskCommand::Resume {
                    task_id: task.id.clone(),
                    prompt: None,
                }),
            )
        };
        let retry_label = if retry_loading {
            "Starting…"
        } else if has_folder_blocked {
            "Clone again"
        } else {
            "Try again"
        };
        actions = actions.child(
            CardButton::new("checkout-retry", retry_label, retry_action)
                .variant(if has_no_access {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Primary
                })
                .icon(IconKind::RotateCcw)
                .enabled(!retry_loading)
                .build(ctx),
        );

        section = section.child(actions);
    }

    Some(section)
}

pub(crate) struct SideChatTab {
    pub test_id: String,
    pub title: String,
    pub selected: bool,
    pub hovered: bool,
    pub leading: Option<Element>,
    pub tooltip: bool,
    pub max_width: f32,
    pub action: UiAction,
}

pub(crate) fn side_chat_tab_bar(
    ctx: &RenderCtx<'_>,
    area: Element,
    selected_id: String,
    list_label: &str,
    tabs: Vec<SideChatTab>,
    trailing: Vec<Element>,
    arrow_navigation: bool,
) -> Element {
    let tokens = ctx.tokens;
    let mut list = scroll_into_view(scroll_axis(area, ScrollAxis::Horizontal), selected_id)
        .with_role(Role::TabList)
        .with_label(list_label)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(10.0)
                .align(Align::Stretch)
                .clip(),
        )
        .arrow_navigation(arrow_navigation);
    if let Some(scroll) = list.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }
    for tab in tabs {
        let fg = if tab.selected {
            tokens.text_strong
        } else if tab.hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let mut label_row = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .align(Align::Center)
                .gap(6.0)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        );
        if let Some(leading) = tab.leading {
            label_row = label_row.child(leading);
        }
        label_row = label_row.child(
            label(
                tab.title.clone(),
                11.0,
                if tab.selected {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                fg,
            )
            .ellipsis(),
        );
        let underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(if tab.selected {
                tokens.accent_color
            } else {
                Color::TRANSPARENT
            });
        let mut tab_el = Element::column(Role::Tab)
            .with_test_id(&tab.test_id)
            .with_label(tab.title.clone())
            .with_selected(tab.selected)
            .with_action(tab.action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(10.0, 2.0, 0.0, 2.0))
                    .gap(8.0)
                    .align(Align::Stretch)
                    .shrink(0.0)
                    .clip(),
            )
            .child(label_row)
            .child(underline);
        if tab.tooltip {
            tab_el = tab_el.with_tooltip(tab.title);
        }
        tab_el.style.max_width = Dim::Px(tab.max_width);
        list = list.child(tab_el);
    }
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .shrink(0.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 18.0))
                .gap(10.0)
                .align(Align::Center),
        )
        .child(list)
        .children(trailing)
}

pub(crate) fn side_chat_footer_style() -> LayoutStyle {
    LayoutStyle::row()
        .w_full()
        .shrink(0.0)
        .padding(Edges::xy(18.0, 11.0))
        .gap(8.0)
        .align(Align::Center)
}
