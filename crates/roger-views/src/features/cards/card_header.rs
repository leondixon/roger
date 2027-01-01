use super::catch_up::catch_up_head_button;
use super::deck::{card_widths, deck_card_inner_width};
use super::head::{
    clank_chip, head_text_style, measure_head_text, meta_sep, model_flag, node_chip, node_menu,
    with_turbo_click, wrap_head_items, HeadItem,
};
use super::note::make_selectable;
use crate::features::status_chips::{issue_linked_text, status_chip};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DocumentsAction, Edges, FontKind, FontWeight, IconKind, MdEvent,
    NativeAction, Role, ScrollAxis, TextAlign, TextStyle, UiAction,
};
use roger_kit::{badge, hstack, mode_toggle, scroll_area, scroll_axis, Tone};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus};
use roger_state::logic::threads::assignments::{
    assigned_issue_key, is_auto_fix_task, thread_ticket_id,
};
use roger_state::logic::threads::routing_feedback::{
    format_task_routing_badge, task_routing_badge_parts,
};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::{DeckCard, DeckCardKind};

use crate::features::routing_badge::badge_extra_width;

pub(super) struct CardHeader<'a> {
    pub id: &'a str,
    pub prefix: &'static str,
    pub task: Option<&'a OrchTask>,
    pub title: &'a str,
    pub status: &'a str,
    pub ink: Color,
    pub icon: Option<Element>,
    pub extras: Vec<HeadItem>,
    pub controls: Vec<Element>,
    pub close: Option<Element>,
    pub position: Option<(String, Color)>,
    pub width: f32,
    pub machine: bool,
}

impl<'a> CardHeader<'a> {
    pub(super) fn new(
        ctx: &RenderCtx<'a>,
        card: &'a DeckCard,
        status: &'a str,
        ink: Color,
        (index, total): (usize, usize),
    ) -> Self {
        let task = ctx.state.task_by_id(&card.task_id);
        let (wide, compare_wide) = card_widths(ctx, card);
        let bound_to_machine = matches!(
            card.kind,
            DeckCardKind::Terminal | DeckCardKind::MachineRun
        );
        Self {
            id: &card.id,
            prefix: "",
            task,
            title: &card.title,
            status,
            ink,
            icon: None,
            extras: Vec::new(),
            controls: Vec::new(),
            close: None,
            position: Some((
                format!("{} / {total}", index + 1),
                ctx.tokens.text_muted,
            )),
            width: deck_card_inner_width(ctx, wide, compare_wide),
            machine: !bound_to_machine && task.is_some_and(|task| task.merged_at.is_none()),
        }
    }

    pub(super) fn with_catch_up(mut self, ctx: &RenderCtx<'_>) -> Self {
        if let Some(task) = self.task {
            self.controls.push(catch_up_head_button(ctx, &task.id).0);
        }
        self
    }
}

pub(super) fn card_header(ctx: &RenderCtx<'_>, header: CardHeader<'_>) -> Element {
    let tokens = ctx.tokens;
    let CardHeader {
        id,
        prefix,
        task,
        title,
        status,
        ink,
        icon,
        extras,
        mut controls,
        close,
        position,
        width,
        machine,
    } = header;
    let test_id = format!("{prefix}card-head");

    let status = hstack(6.0)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(icon.unwrap_or_else(|| {
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(ink)
                .with_radius(3.0)
        }))
        .child(
            Element::text(
                status,
                head_text_style(FontKind::Sans, FontWeight::SemiBold, ink),
            )
            .with_letter_spacing_em(0.02)
            .with_test_id(format!("{prefix}card-status")),
        );

    if let Some(task) = task.filter(|task| !is_settled(task)) {
        let toggle_id = format!("{prefix}card-autonomy-toggle");
        controls.push(with_turbo_click(
            ctx,
            mode_toggle(
                &toggle_id,
                ctx.state.autonomy_tag(&task.id),
                ctx.state.is_autonomous(&task.id),
                UiAction::ToggleCardAutonomy(task.id.clone()),
                ctx.is_hovered(&toggle_id),
                tokens,
            )
            .with_label(format!("Autonomous mode for {}", task.title)),
            &task.id,
        ));
    }

    if ctx.is_compact() {
        controls.extend(close.clone());
    }

    let title = make_selectable(
        Element::text(
            strip_status_refs(title).into_owned(),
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
        .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0))
        .with_letter_spacing_em(-0.018)
        .with_role(Role::Heading),
        format!("{prefix}card-title-{id}"),
    )
    .with_test_id(format!("{prefix}card-title"));

    let meta = meta_items(ctx, task, prefix, extras, machine);
    let menu = task
        .filter(|_| machine)
        .and_then(|task| node_menu(ctx, task, prefix));

    if ctx.is_compact() {
        let chips = meta.into_iter().map(|item| item.element).collect();
        return compact_head(ctx, &test_id, id, vec![status], controls, Some(title), chips)
            .children(menu);
    }

    let pos = position.map(|(text, color)| {
        Element::text(
            text,
            TextStyle {
                align: TextAlign::Right,
                ..head_text_style(FontKind::Mono, FontWeight::Regular, color)
            },
        )
        .with_style(LayoutStyle::default().shrink(0.0))
    });
    let top = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Start)
                .gap(16.0)
                .shrink(0.0),
        )
        .child(title)
        .child(
            hstack(12.0)
                .with_style(LayoutStyle::row().gap(12.0).align(Align::Center).shrink(0.0))
                .child(status)
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().align(Align::Center).gap(8.0).shrink(0.0))
                        .children(controls)
                        .children(pos)
                        .children(close),
                ),
        );
    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 12.0))
                .gap(5.0)
                .shrink(0.0),
        )
        .child(top)
        .children((!meta.is_empty()).then(|| {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(wrap_head_items(meta, width, tokens))
        }))
        .children(menu)
}

fn is_settled(task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Cancelled
        || task.merged_at.is_some()
        || task.acknowledged_at.is_some()
}

fn meta_items(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    prefix: &str,
    extras: Vec<HeadItem>,
    machine: bool,
) -> Vec<HeadItem> {
    let Some(task) = task else {
        return extras;
    };
    let tokens = ctx.tokens;
    let mut items = Vec::new();
    items.extend(ticket_item(ctx, task));
    if is_auto_fix_task(task) {
        items.push(HeadItem::without_sep(
            badge("Auto-fix", Tone::Accent, tokens),
            measure_head_text("Auto-fix", FontKind::Sans, 10.5, FontWeight::Medium) + 14.0,
        ));
    }
    items.extend(
        source_thread_chips(ctx, Some(task), &format!("{prefix}card"))
            .into_iter()
            .map(|(chip, width)| HeadItem::new(chip, width)),
    );
    if let Some(project) = ctx
        .state
        .project_name_for(task.project_id.as_deref())
        .filter(|name| !name.is_empty())
    {
        let width =
            measure_head_text(&project, FontKind::Sans.normal(), 11.0, FontWeight::Regular);
        items.push(HeadItem::new(
            Element::text(
                project,
                head_text_style(FontKind::Sans, FontWeight::Regular, tokens.text_muted),
            )
            .ellipsis(),
            width,
        ));
    }
    if machine {
        if let Some((chip, width)) = node_chip(ctx, task, prefix) {
            items.push(HeadItem::new(chip, width));
        }
    }
    if let Some((chip, width)) = clank_chip(ctx, task) {
        items.push(HeadItem::new(chip, width));
    }
    if let Some(flag) = model_flag(ctx, task) {
        let models = ctx.state.features.settings.models.as_ref();
        let shown = format_task_routing_badge(task, models);
        let parts = task_routing_badge_parts(task, ctx.state.settings.as_ref(), models);
        let width = measure_head_text(&shown, FontKind::Sans.normal(), 11.0, FontWeight::Regular)
            + badge_extra_width(&parts)
            + 14.0;
        items.push(HeadItem::new(flag, width));
    }
    items.extend(extras);
    if let Some(branch) = task.branch.as_deref().filter(|branch| !branch.is_empty()) {
        items.push(branch_copy(ctx, &task.id, prefix, branch));
    }
    items
}

fn ticket_item(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<HeadItem> {
    let tokens = ctx.tokens;
    if let Some(key) = assigned_issue_key(task) {
        let width = measure_head_text(key, FontKind::Sans.normal(), 11.0, FontWeight::SemiBold);
        let element = match ctx.state.issue_link(key) {
            Some(url) => issue_link(ctx, key.to_string(), url),
            None => issue_linked_text(
                ctx,
                key,
                head_text_style(FontKind::Sans, FontWeight::SemiBold, tokens.text_primary),
                false,
            )
            .with_tooltip(format!("This thread is assigned {key}"))
            .with_style(LayoutStyle::default().shrink(0.0)),
        };
        return Some(HeadItem::new(element, width));
    }
    let id = thread_ticket_id(task, &ctx.state.ticket_prefixes())?;
    let width = measure_head_text(&id, FontKind::Mono.normal(), 11.0, FontWeight::Medium);
    Some(HeadItem::new(
        Element::text(
            id,
            head_text_style(FontKind::Mono, FontWeight::Medium, tokens.text_muted),
        )
        .with_tooltip("Internal ticket")
        .with_style(LayoutStyle::default().shrink(0.0)),
        width,
    ))
}

fn source_thread_chips(
    ctx: &RenderCtx<'_>,
    task: Option<&OrchTask>,
    prefix: &str,
) -> Vec<(Element, f32)> {
    let Some(t) = task else {
        return Vec::new();
    };
    let tokens = ctx.tokens;
    let auto_fix = is_auto_fix_task(t);
    t.source_task_ids
        .iter()
        .map(|source_id| {
            let source_ref = ctx.state.format_source_thread_ref(source_id);
            if auto_fix {
                let chip_data = ctx.state.reference_chip(source_id, &source_ref);
                let width =
                    measure_head_text("Fixes", FontKind::Sans.normal(), 11.0, FontWeight::Regular)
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
                    .child(
                        Element::text(
                            "Fixes",
                            head_text_style(FontKind::Sans, FontWeight::Regular, tokens.text_muted),
                        )
                        .with_style(LayoutStyle::default().shrink(0.0)),
                    )
                    .child(status_chip(
                        ctx,
                        &format!("{prefix}-source-chip"),
                        source_id,
                        &source_ref,
                    ));
                return (row, width);
            }
            let tid = format!("{prefix}-source-chip-{source_id}");
            let hovered = ctx.is_hovered(&tid);
            let el = Element::row(Role::Button)
                .with_test_id(tid)
                .with_label(format!("From {source_ref}"))
                .with_action(UiAction::OpenThreadCard(source_id.clone()))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .px(6.0)
                        .py(1.5)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(4.0)
                .child(Element::text(
                    format!("From {source_ref}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.2,
                        color: if hovered {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        },
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            (el, 80.0)
        })
        .collect()
}

const BRANCH_MAX_WIDTH: f32 = 220.0;

fn issue_link(ctx: &RenderCtx<'_>, key: String, url: String) -> Element {
    let tokens = ctx.tokens;
    let test_id = "card-ticket-open";
    let lit = ctx.is_hovered(test_id) || ctx.is_focused(test_id);
    let color = if lit {
        tokens.accent_text
    } else {
        tokens.text_primary
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(format!("Open {key} in Linear"))
        .with_tooltip(format!("Open {key} in Linear"))
        .with_action(UiAction::Native(NativeAction::OpenExternal(url)))
        .with_focusable(true)
        .with_focused(ctx.is_focused(test_id))
        .with_cursor(CursorKind::Pointer)
        .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
        .child(Element::text(
            key,
            head_text_style(FontKind::Sans, FontWeight::SemiBold, color),
        ))
}

fn branch_copy(ctx: &RenderCtx<'_>, task_id: &str, prefix: &str, branch: &str) -> HeadItem {
    let tokens = ctx.tokens;
    let test_id = &*format!("{prefix}card-branch-copy");
    let document = format!("card-branch:{task_id}");
    let copied = ctx.state.is_copied(&document);
    let lit = ctx.is_hovered(test_id) || ctx.is_focused(test_id);
    let (icon, text, color) = if copied {
        (IconKind::Check, "Copied", tokens.success)
    } else if lit {
        (IconKind::GitBranch, branch, tokens.text_primary)
    } else {
        (IconKind::GitBranch, branch, tokens.text_muted)
    };
    let width = (15.0
        + measure_head_text(text, FontKind::Mono.normal(), 11.0, FontWeight::Regular))
    .ceil()
    .min(BRANCH_MAX_WIDTH);
    let mut style = LayoutStyle::row()
        .gap(4.0)
        .align(Align::Center)
        .min_w(0.0)
        .shrink(1.0)
        .clip();
    style.max_width = Dim::Px(BRANCH_MAX_WIDTH);
    let element = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(if copied {
            "Copied".to_string()
        } else {
            format!("Copy branch {branch}")
        })
        .with_tooltip(branch)
        .with_action(
            DocumentsAction::Event {
                document: document.clone(),
                task_id: None,
                chat_id: None,
                event: MdEvent::CopyCode {
                    block: document,
                    code: branch.to_string(),
                },
            }
            .into(),
        )
        .with_focusable(true)
        .with_focused(ctx.is_focused(test_id))
        .with_cursor(CursorKind::Pointer)
        .with_style(style)
        .child(Element::icon(icon, color, 11.0))
        .child(
            Element::text(
                text,
                head_text_style(FontKind::Mono, FontWeight::Regular, color),
            )
            .ellipsis(),
        );
    HeadItem::new(element, width)
}

fn compact_head(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    scroll_key: &str,
    lead: Vec<Element>,
    actions: Vec<Element>,
    title: Option<Element>,
    chips: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let top = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(7.0)
                        .align(Align::Center)
                        .clip(),
                )
                .children(lead),
        )
        .children(actions);
    let mut head = Element::column(Role::Region)
        .with_test_id(test_id)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .child(top)
        .children(title.map(|mut title| {
            title.style.max_width = Dim::Percent(100.0);
            title.style.min_width = Dim::Px(0.0);
            title.style.flex_shrink = 0.0;
            title
        }));
    if chips.is_empty() {
        return head;
    }
    let id = format!("card-head-chips:{scroll_key}");
    let mut line = scroll_axis(scroll_area(ctx.ui, &id, tokens), ScrollAxis::Horizontal)
        .with_test_id("card-head-chips")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        );
    if let Some(scroll) = line.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }
    for (i, mut chip) in chips.into_iter().enumerate() {
        if i > 0 {
            line = line.child(meta_sep(tokens));
        }
        chip.style.flex_shrink = 0.0;
        line = line.child(chip);
    }
    head = head.child(line);
    head
}
