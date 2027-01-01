use super::deck::deck_card_inner_width;
use super::shell::key_hint;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DockAction, Edges, FontKind, FontWeight, IconKind,
    InspectorTab, ResolvedTokens, Role, ScrollAxis, SettingsAction, TextAlign, TextMeasurer, TextStyle,
    ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    button, hstack, menu, scroll_area, scroll_axis, status_dot, ButtonVariant, MenuItem, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle, Placement};
use roger_protocol::{
    is_every_machine, HubWorkerView, MachineRole, NodeRoutingMode, OrchTask, WorkerNodeStatus,
};
use roger_state::features::settings::hub::{HubStatusTone, HUB_NODE};
use roger_state::features::settings::effective_worker_max_slots;
use roger_state::logic::integrations::provider_limits::with_standing_in_note;
use crate::features::routing_badge::{
    badge_extra_width, task_classification_badge, BadgeSize,
};
use roger_state::logic::threads::routing_feedback::task_routing_escalation_note;
use roger_state::logic::integrations::request_origin::request_origin_label;
use roger_state::logic::plan::card_deck::should_show_card_header_title;
use roger_state::logic::threads::assignments::{assigned_issue_key, internal_ticket_id};
use roger_text::FontEngine;
use std::sync::OnceLock;

static HEAD_FONTS: OnceLock<FontEngine> = OnceLock::new();

pub(crate) fn measure_head_text(
    text: &str,
    font: FontKind,
    size: f32,
    weight: FontWeight,
) -> f32 {
    HEAD_FONTS
        .get_or_init(FontEngine::new)
        .measure(
            text,
            &TextStyle {
                font,
                size,
                weight,
                line_height: 1.35,
                color: Color::WHITE,
                align: TextAlign::Left,
                wrap: false,
            },
            None,
        )
        .width
}

pub(crate) const HEAD_LINE_HEIGHT: f32 = 1.45;

pub(crate) fn head_text_style(font: FontKind, weight: FontWeight, color: Color) -> TextStyle {
    TextStyle {
        font: font.normal(),
        size: 11.0,
        weight,
        line_height: HEAD_LINE_HEIGHT,
        color,
        align: TextAlign::Left,
        wrap: false,
    }
}

pub(crate) fn meta_sep(tokens: &ResolvedTokens) -> Element {
    Element::text(
        "·",
        head_text_style(
            FontKind::Sans,
            FontWeight::Regular,
            tokens.text_muted.with_alpha(0.55),
        ),
    )
    .with_style(LayoutStyle::default().margin(Edges::xy(-1.5, 0.0)).shrink(0.0))
}

pub(crate) struct HeadItem {
    pub element: Element,
    pub width: f32,
    pub sep: bool,
}

impl HeadItem {
    pub(crate) fn new(element: Element, width: f32) -> Self {
        Self {
            element,
            width,
            sep: true,
        }
    }

    pub(crate) fn without_sep(element: Element, width: f32) -> Self {
        Self {
            element,
            width,
            sep: false,
        }
    }
}

pub(crate) fn wrap_head_items(
    items: Vec<HeadItem>,
    max_width: f32,
    tokens: &ResolvedTokens,
) -> Element {
    let limit = max_width.max(160.0);
    let dot_sep_w =
        (measure_head_text("·", FontKind::Sans.normal(), 11.0, FontWeight::Regular) - 3.0).max(1.0)
            + 14.0;
    let mut rows: Vec<Vec<Element>> = Vec::new();
    let mut current: Vec<Element> = Vec::new();
    let mut used = 0.0_f32;

    for item in items {
        let sep_w = if item.sep && !current.is_empty() {
            dot_sep_w
        } else if !current.is_empty() {
            7.0
        } else {
            0.0
        };
        if !current.is_empty() && used + sep_w + item.width > limit {
            rows.push(std::mem::take(&mut current));
            used = 0.0;
        }
        if !current.is_empty() {
            if item.sep {
                current.push(meta_sep(tokens));
                used += dot_sep_w;
            } else {
                used += 7.0;
            }
        }
        used += item.width;
        current.push(item.element);
    }
    if !current.is_empty() {
        rows.push(current);
    }

    let make_row = |children: Vec<Element>| {
        Element::row(Role::Region)
            .with_normal_tracking()
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_h(11.0 * HEAD_LINE_HEIGHT)
                    .gap(7.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .clip(),
            )
            .children(children)
    };

    if rows.len() <= 1 {
        let mut row = make_row(rows.into_iter().next().unwrap_or_default());
        row.style = row.style.grow(1.0).shrink(1.0);
        return row;
    }

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(7.0)
                .clip(),
        )
        .children(rows.into_iter().map(make_row))
}

pub(super) fn compact_head(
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

fn meta(ctx: &RenderCtx<'_>, text: impl Into<String>) -> Element {
    Element::text(
        text,
        head_text_style(FontKind::Sans, FontWeight::Regular, ctx.tokens.text_muted),
    )
}

fn internal_id(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<String> {
    let prefixes = ctx
        .state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    internal_ticket_id(task, &prefixes)
}

pub(crate) fn model_flag(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    const ID: &str = "card-model-flag";
    let tokens = ctx.tokens;
    let models = ctx.state.features.settings.models.as_ref();
    let (badge, name, _parts) = task_classification_badge(ctx, task, BadgeSize::Regular)?;
    let flagged = ctx.state.is_model_flagged(&task.id);
    let mut title = if flagged {
        format!("{name} — Classification flagged (click to fix again)")
    } else {
        format!("{name} — Click to fix classification")
    };
    if let Some(esc) = task_routing_escalation_note(task) {
        title = format!("{title}\n{esc}");
    }
    let focused = ctx.is_focused(ID);
    let lit = ctx.is_hovered(ID) || focused;
    let flag = if flagged || lit {
        tokens.warning
    } else {
        tokens.text_muted.with_alpha(0.45)
    };
    let border = if focused {
        tokens.focus_ring
    } else if lit {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    Some(
        Element::row(Role::Button)
            .with_test_id(ID)
            .with_label(format!("Fix classification ({name})"))
            .with_tooltip(with_standing_in_note(
                &title,
                task.preferred_model.as_deref(),
                models,
            ))
            .with_action(DockAction::FlagModel(task.id.clone()).into())
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(5.0, 1.0))
                    .margin(Edges::xy(-6.0, -1.0))
                    .gap(4.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(1.0),
            )
            .with_background(if lit {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_border(Border::new(1.0, border))
            .with_radius(5.0)
            .child(badge)
            .child(Element::icon(IconKind::Flag, flag, 10.0)),
    )
}

const LOCAL_NODE: &str = "local";
const CARD_NODE_CHIP: &str = "card-node-chip";
const CARD_NODE_MENU: &str = "card-node-menu";
const HUB_TOOLTIP: &str = "Runs on the hub itself. Only used when you pick it.";

fn worker_status_color(status: WorkerNodeStatus, tokens: &ResolvedTokens) -> Color {
    match status {
        WorkerNodeStatus::Online => tokens.success,
        WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => tokens.warning,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => tokens.text_muted,
    }
}

pub(crate) fn node_label(ctx: &RenderCtx<'_>, node_id: Option<&str>) -> String {
    match node_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
    {
        None => "Auto".to_string(),
        Some(id) if id.eq_ignore_ascii_case(LOCAL_NODE) => ctx.state.this_machine_label(),
        Some(id) if is_every_machine(id) => "Every machine".to_string(),
        Some(HUB_NODE) => ctx
            .state
            .away_hub_label()
            .unwrap_or_else(|| ctx.state.this_machine_label()),
        Some(id) => ctx
            .state
            .workers
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.name.clone())
            .or_else(|| hub_worker(ctx, id).map(|w| w.name.clone()))
            .unwrap_or_else(|| id.to_string()),
    }
}

fn hub_worker<'a>(ctx: &RenderCtx<'a>, id: &str) -> Option<&'a HubWorkerView> {
    ctx.state.features.settings.hub.workers.iter().find(|w| w.id == id)
}

pub(crate) fn node_status_color(ctx: &RenderCtx<'_>, node_id: Option<&str>) -> Option<Color> {
    let id = node_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))?;
    if ctx.state.machine_role() == MachineRole::Hub && ctx.state.is_hub_node(id) {
        return Some(ctx.tokens.success);
    }
    if id.eq_ignore_ascii_case(LOCAL_NODE) {
        return None;
    }
    if id == HUB_NODE {
        ctx.state.away_hub_label()?;
        let hub = &ctx.state.features.settings.hub;
        if hub.is_unreachable() {
            return Some(ctx.tokens.warning);
        }
        return Some(match hub.status_line(ctx.state.now_ms).0 {
            HubStatusTone::Success | HubStatusTone::Neutral => ctx.tokens.success,
            HubStatusTone::Warning => ctx.tokens.warning,
            HubStatusTone::Danger => ctx.tokens.danger,
        });
    }
    let status = match ctx.state.workers.iter().find(|w| w.id == id) {
        Some(worker) => worker.status,
        None => hub_worker(ctx, id)?.status,
    };
    Some(worker_status_color(status, ctx.tokens))
}

fn is_node_excluded(ctx: &RenderCtx<'_>, node_id: &str) -> bool {
    if ctx.state.machine_role() == MachineRole::Hub && ctx.state.is_hub_node(node_id) {
        return false;
    }
    ctx.state.settings.as_ref().is_some_and(|s| {
        s.node_routing_excluded_nodes
            .iter()
            .any(|id| id.trim().eq_ignore_ascii_case(node_id))
    })
}

fn toggle_node_excluded_action(ctx: &RenderCtx<'_>, node_id: &str) -> UiAction {
    let mut next: Vec<String> = ctx
        .state
        .settings
        .as_ref()
        .map(|s| s.node_routing_excluded_nodes.clone())
        .unwrap_or_default();
    if let Some(pos) = next
        .iter()
        .position(|id| id.trim().eq_ignore_ascii_case(node_id))
    {
        next.remove(pos);
    } else {
        next.push(node_id.to_string());
    }
    SettingsAction::Patch(serde_json::json!({
        "node_routing_excluded_nodes": next,
    }))
    .into()
}

fn apply_exclusion_state(
    ctx: &RenderCtx<'_>,
    entry: MenuItem,
    node_id: &str,
) -> MenuItem {
    let excluded = is_node_excluded(ctx, node_id);
    let entry = entry
        .on_context(toggle_node_excluded_action(ctx, node_id))
        .muted(excluded)
        .strikethrough(excluded);
    if excluded {
        entry
            .disabled(true)
            .badge("Excluded")
            .tooltip("No new threads start here · right-click to include")
    } else {
        entry.tooltip("Right-click to exclude (no new threads start here)")
    }
}

fn hub_menu_item(
    ctx: &RenderCtx<'_>,
    id: String,
    name: String,
    node_id: &str,
    action: UiAction,
) -> MenuItem {
    let mut item = MenuItem::new(id, name, action).tooltip(HUB_TOOLTIP);
    item.icon = Some(IconKind::Server);
    item.icon_color = node_status_color(ctx, Some(node_id));
    item
}

pub(crate) fn node_menu_items(
    ctx: &RenderCtx<'_>,
    id_prefix: &str,
    selected: Option<&str>,
    make_action: impl Fn(Option<String>) -> UiAction,
) -> Vec<MenuItem> {
    let chosen = selected
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"));
    let auto_mode = ctx
        .state
        .settings
        .as_ref()
        .map(|s| s.node_routing_mode)
        .unwrap_or_default();
    let auto_label = match auto_mode {
        NodeRoutingMode::Balanced => "Auto (balanced)",
        NodeRoutingMode::PreferWorkers => "Auto (prefer workers)",
        NodeRoutingMode::LocalFirst => "Auto (overflow)",
    };
    let local_id = format!("{id_prefix}-local");
    let local_action = make_action(Some(LOCAL_NODE.to_string()));
    let local_item = if ctx.state.machine_role() == MachineRole::Hub {
        ctx.state.offers_hub().then(|| {
            let name = ctx.state.this_machine_label();
            hub_menu_item(ctx, local_id, name, LOCAL_NODE, local_action)
                .checked(chosen.is_some_and(|id| ctx.state.is_hub_node(id)))
        })
    } else {
        let item = MenuItem::new(local_id, ctx.state.this_machine_label(), local_action)
            .checked(chosen.is_some_and(|id| id.eq_ignore_ascii_case(LOCAL_NODE)));
        Some(apply_exclusion_state(ctx, item, LOCAL_NODE))
    };
    let mut items = vec![MenuItem::new(
        format!("{id_prefix}-auto"),
        auto_label,
        make_action(None),
    )
    .checked(chosen.is_none())];
    items.extend(local_item);
    let mut added_worker = false;
    items.extend(ctx.state.workers.iter().enumerate().map(|(index, worker)| {
        added_worker = true;
        let slots = format!(
            "{}/{}",
            worker.telemetry.active_slots,
            effective_worker_max_slots(worker)
        );
        let mut entry = apply_exclusion_state(
            ctx,
            MenuItem::new(
                format!("{id_prefix}-{}", worker.id),
                worker.name.clone(),
                make_action(Some(worker.id.clone())),
            )
            .checked(chosen == Some(worker.id.as_str()))
            .hint(slots),
            &worker.id,
        );
        entry.icon = Some(IconKind::Server);
        entry.icon_color = Some(worker_status_color(worker.status, ctx.tokens));
        entry.separator_before = index == 0;
        entry
    }));
    items.extend(
        ctx.state
            .features
            .settings
            .hub
            .workers
            .iter()
            .filter(|worker| !ctx.state.workers.iter().any(|local| local.id == worker.id))
            .enumerate()
            .map(|(index, worker)| {
                let mut entry = MenuItem::new(
                    format!("{id_prefix}-{}", worker.id),
                    worker.name.clone(),
                    make_action(Some(worker.id.clone())),
                )
                .checked(chosen == Some(worker.id.as_str()))
                .hint(format!("{}/{}", worker.active_slots, worker.max_slots));
                entry.icon = Some(IconKind::Server);
                entry.icon_color = Some(worker_status_color(worker.status, ctx.tokens));
                entry.separator_before = !added_worker && index == 0;
                entry
            }),
    );
    items
}

/// why: a thread never moves between Macs, so only one that has yet to start can go to the hub.
pub(crate) fn new_thread_node_items(
    ctx: &RenderCtx<'_>,
    id_prefix: &str,
    selected: Option<&str>,
    make_action: impl Fn(Option<String>) -> UiAction,
) -> Vec<MenuItem> {
    let away = ctx.state.away_hub_label().filter(|_| ctx.state.offers_hub());
    let hub = away.map(|name| {
        let id = format!("{id_prefix}-hub");
        let action = make_action(Some(HUB_NODE.to_string()));
        let item = hub_menu_item(ctx, id, name, HUB_NODE, action)
            .checked(selected == Some(HUB_NODE));
        if ctx.state.features.settings.hub.is_unreachable() {
            item.badge("Offline")
        } else {
            item
        }
    });
    let mut items = node_menu_items(ctx, id_prefix, selected, make_action);
    if let Some(hub) = hub {
        items.insert(2, hub);
    }
    items
}

pub(crate) fn with_turbo_click(ctx: &RenderCtx<'_>, toggle: Element, task_id: &str) -> Element {
    if !ctx.state.can_lead_turbo(task_id) {
        return toggle;
    }
    let tooltip = if ctx.state.is_turbo(task_id) {
        "Turbo on — splits its work across your machines. Click to turn off"
    } else if ctx.state.is_autonomous(task_id) {
        "Autonomous mode on — click to turn off, Shift-click for Turbo"
    } else {
        "Turn on autonomous mode for this thread. Shift-click for Turbo"
    };
    toggle
        .with_tooltip(tooltip)
        .on_shift_click(UiAction::ToggleCardTurbo(task_id.to_string()))
}

pub(crate) fn node_chip(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<(Element, f32)> {
    let explicit_req = task
        .requested_node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
    let current_name = task.node_name.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if explicit_req.is_none()
        && current_name.is_none()
        && ctx.state.workers.is_empty()
        && ctx.state.features.settings.hub.workers.is_empty()
    {
        return None;
    }
    let display = match explicit_req {
        Some(id) if id.eq_ignore_ascii_case(LOCAL_NODE) => ctx.state.this_machine_label(),
        Some(id) => ctx
            .state
            .workers
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.name.clone())
            .or_else(|| hub_worker(ctx, id).map(|w| w.name.clone()))
            .or_else(|| current_name.map(str::to_string))
            .unwrap_or_else(|| id.to_string()),
        None => current_name.unwrap_or("Auto").to_string(),
    };
    let tokens = ctx.tokens;
    let open = ctx.ui.popovers.is_open(CARD_NODE_MENU);
    let focused = ctx.is_focused(CARD_NODE_CHIP);
    let lit = open || ctx.is_hovered(CARD_NODE_CHIP) || focused;
    let fg = if lit {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let icon_color = node_status_color(
        ctx,
        explicit_req.or(task.node_id.as_deref()),
    )
    .unwrap_or(fg);
    let border = if focused {
        tokens.focus_ring
    } else if lit {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    let excluded = explicit_req.is_some_and(|id| is_node_excluded(ctx, id));
    let width = (15.0
        + measure_head_text(&display, FontKind::Sans.normal(), 11.0, FontWeight::Regular)
        + if excluded {
            4.0 + measure_head_text("Excluded", FontKind::Sans.normal(), 11.0, FontWeight::Regular)
        } else {
            0.0
        })
        .min(220.0);
    let mut chip = Element::row(Role::Button)
        .with_test_id(CARD_NODE_CHIP)
        .with_label(format!("Execution machine: {display}"))
        .with_tooltip(format!("Runs on {display} — Click to change execution machine"))
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: CARD_NODE_MENU.to_string(),
            anchor: AnchorTo::Node(CARD_NODE_CHIP.to_string()),
        }))
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .margin(Edges::xy(-6.0, -1.0))
                .gap(4.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w(220.0)
                .shrink(1.0),
        )
        .with_background(if lit {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(5.0)
        .child(Element::icon(IconKind::Server, icon_color, 11.0))
        .child(
            Element::text(
                display,
                head_text_style(FontKind::Sans, FontWeight::Regular, fg),
            )
            .ellipsis(),
        );
    if excluded {
        chip = chip.child(
            Element::text(
                "Excluded",
                head_text_style(FontKind::Sans, FontWeight::Regular, tokens.warning),
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    Some((chip, width))
}

pub(crate) fn clank_chip(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<(Element, f32)> {
    let clank = task.clank.as_ref()?;
    let tokens = ctx.tokens;
    let mut text = format!("Clank {}/{}", clank.merged, clank.total);
    if clank.retrying > 0 {
        text.push_str(&format!(" · {} retrying", clank.retrying));
    }
    if clank.handed_back > 0 {
        text.push_str(&format!(" · {} handed back", clank.handed_back));
    }
    let color = if clank.handed_back > 0 || clank.retrying > 0 {
        tokens.warning
    } else {
        tokens.accent_text
    };
    let width = 15.0 + measure_head_text(&text, FontKind::Sans.normal(), 11.0, FontWeight::Regular);
    let chip = Element::row(Role::Region)
        .with_label(format!("Clank swarm: {text}"))
        .with_tooltip(format!(
            "Clank swarm: {} merged, {} running, {} waiting, {} retrying, {} handed back of {}",
            clank.merged, clank.running, clank.waiting, clank.retrying, clank.handed_back, clank.total
        ))
        .with_style(
            LayoutStyle::row()
                .gap(4.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::Layers, color, 11.0))
        .child(
            Element::text(text, head_text_style(FontKind::Sans, FontWeight::Regular, color))
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    Some((chip, width))
}

pub(crate) fn node_menu(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let task_id = task.id.clone();
    let items = node_menu_items(
        ctx,
        "card-node-opt",
        task.requested_node_id.as_deref(),
        move |node_id| UiAction::SetTaskNode {
            task_id: task_id.clone(),
            node_id,
        },
    );
    menu(ctx.ui, CARD_NODE_MENU, Placement::default(), items, ctx.tokens)
}

pub(super) fn request_head(
    ctx: &RenderCtx<'_>,
    kind: &str,
    task: Option<&OrchTask>,
    chat_id: Option<&str>,
    heading: &str,
    (index, total): (usize, usize),
) -> Element {
    let tokens = ctx.tokens;
    let (tone, kind_color) = if kind == "Approval" {
        (Tone::Warning, tokens.warning)
    } else {
        (Tone::Danger, tokens.danger)
    };
    let kind_font = FontKind::Sans.tracked(11.0 * 0.02);
    let mut items = vec![HeadItem::without_sep(
        hstack(6.0)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
            .child(status_dot(tone, 6.0, tokens))
            .child(
                Element::text(kind, head_text_style(FontKind::Sans, FontWeight::SemiBold, kind_color))
                    .with_letter_spacing_em(0.02),
            ),
        12.0 + measure_head_text(kind, kind_font, 11.0, FontWeight::SemiBold),
    )];

    let mut title_item = None;
    match task {
        None => {
            let launcher = ctx.state.chat.as_ref().map(|chat| chat.id.as_str());
            let origin = request_origin_label(chat_id, launcher);
            let width =
                measure_head_text(origin, FontKind::Sans.normal(), 11.0, FontWeight::Regular);
            items.push(HeadItem::new(
                meta(ctx, origin).with_style(LayoutStyle::default().shrink(0.0)),
                width,
            ));
        }
        Some(task) => {
            if should_show_card_header_title(Some(&task.title), Some(heading)) {
                let mut title = crate::features::status_chips::issue_linked_text(
                    ctx,
                    task.title.as_str(),
                    head_text_style(FontKind::Sans, FontWeight::Medium, tokens.text_primary),
                    false,
                )
                .ellipsis();
                title.style.max_width = Dim::Px(262.0);
                let width = measure_head_text(
                    &task.title,
                    FontKind::Sans.normal(),
                    11.0,
                    FontWeight::Medium,
                )
                .min(262.0);
                title_item = Some(HeadItem::new(
                    title.with_tooltip(task.title.clone()),
                    width,
                ));
            }
            if let Some(key) = assigned_issue_key(task) {
                let width =
                    measure_head_text(key, FontKind::Sans.normal(), 11.0, FontWeight::SemiBold);
                items.push(HeadItem::new(
                    crate::features::status_chips::issue_linked_text(
                        ctx,
                        key,
                        head_text_style(FontKind::Sans, FontWeight::SemiBold, tokens.text_primary),
                        false,
                    )
                    .with_tooltip(format!("This thread is assigned {key}"))
                    .with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            } else if let Some(id) = internal_id(ctx, task) {
                let width =
                    measure_head_text(&id, FontKind::Mono.normal(), 11.0, FontWeight::Medium);
                items.push(HeadItem::new(
                    Element::text(
                        id,
                        head_text_style(FontKind::Mono, FontWeight::Medium, tokens.text_muted),
                    )
                    .with_tooltip("Internal ticket")
                    .with_style(LayoutStyle::default().shrink(0.0)),
                    width,
                ));
            }
            if let Some(project) = ctx.state.project_name_for(task.project_id.as_deref()) {
                let width = measure_head_text(
                    &project,
                    FontKind::Sans.normal(),
                    11.0,
                    FontWeight::Regular,
                );
                items.push(HeadItem::new(meta(ctx, project).ellipsis(), width));
            }
            if let Some(branch) = task.branch.as_deref().filter(|branch| !branch.is_empty()) {
                let width = 15.0
                    + measure_head_text(branch, FontKind::Mono.normal(), 11.0, FontWeight::Regular);
                let name = hstack(4.0)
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
                            head_text_style(FontKind::Mono, FontWeight::Regular, tokens.text_muted),
                        )
                        .ellipsis(),
                    );
                items.push(HeadItem::new(name, width));
            }
            if let Some((badge, model_text, parts)) =
                task_classification_badge(ctx, task, BadgeSize::Regular)
            {
                let mut tip = task.model.clone();
                if let Some(esc) = task_routing_escalation_note(task) {
                    tip = format!("{tip}\n{esc}");
                }
                let width = measure_head_text(
                    &model_text,
                    FontKind::Sans.normal(),
                    11.0,
                    FontWeight::Regular,
                ) + badge_extra_width(&parts);
                items.push(HeadItem::new(badge.with_tooltip(tip), width));
            }
        }
    }

    if ctx.is_compact() {
        let mut elements = items.into_iter().map(|item| item.element);
        let lead = elements.by_ref().take(2).collect();
        return compact_head(
            ctx,
            "request-head",
            heading,
            lead,
            Vec::new(),
            title_item.map(|item| item.element),
            elements.collect(),
        );
    }
    if let Some(title) = title_item {
        items.insert(1, title);
    }
    let pos_text = format!("{} / {total}", index + 1);
    let right_w =
        measure_head_text(&pos_text, FontKind::Mono.normal(), 11.0, FontWeight::Regular) + 12.0;
    let left = wrap_head_items(
        items,
        deck_card_inner_width(ctx, false, false) - right_w,
        tokens,
    );

    Element::row(roger_core::Role::Region)
        .with_test_id("request-head")
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(
            Element::text(
                pos_text,
                TextStyle {
                    align: TextAlign::Right,
                    ..head_text_style(FontKind::Mono, FontWeight::Regular, tokens.text_muted)
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestButtonTone {
    Primary,
    Secondary,
    QuietDanger,
    Danger,
    Ghost,
}

pub(super) fn danger_soft(tokens: &ResolvedTokens) -> Color {
    tokens.danger.with_alpha(if tokens.theme == ThemeMode::Dark { 0.14 } else { 0.09 })
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
pub(super) fn request_action_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    tone: RequestButtonTone,
    icon: Option<(IconKind, f32)>,
    kbd: Option<&str>,
    pill_badge: Option<&str>,
    action: UiAction,
    disabled: bool,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(test_id);
    let focused = !disabled && ctx.is_focused(test_id);
    let (bg, fg) = match tone {
        RequestButtonTone::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            tokens.text_on_accent,
        ),
        RequestButtonTone::Secondary => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        RequestButtonTone::QuietDanger => (
            if hovered {
                danger_soft(tokens)
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.danger
            } else {
                tokens.text_secondary
            },
        ),
        RequestButtonTone::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::WHITE,
        ),
        RequestButtonTone::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
    };
    let text = text.into();
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .padding(Edges::xy(12.0, 0.0))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_md)
        .with_action(action)
        .with_disabled(disabled)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        });
    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    if let Some((icon_kind, size)) = icon {
        el = el.child(Element::icon(icon_kind, fg, size));
    }
    if !text.is_empty() {
        el = el.child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: 12.5,
                weight: FontWeight::Medium,
                line_height: 16.0 / 12.5,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if let Some(badge_text) = pill_badge {
        el = el.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .h(16.0)
                        .px(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_hover)
                .with_radius(999.0)
                .child(Element::text(
                    badge_text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 10.0,
                        weight: FontWeight::Medium,
                        line_height: 1.6,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
        );
    }
    if let Some(key) = key_hint(ctx, kbd) {
        el = el.child(Element::text(
            key,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Medium,
                line_height: 16.0 / 11.0,
                color: fg.with_alpha(0.7),
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    if disabled {
        el.with_effects(0.5, 0.0, 0.0)
    } else {
        el
    }
}

pub(super) fn request_mono_pill(tokens: &ResolvedTokens, text: impl Into<String>) -> Element {
    Element::row(Role::Badge)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 1.0))
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_hover)
        .with_radius(999.0)
        .child(
            Element::text(
                text,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        )
}

pub(super) fn artifacts_footer(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let count = roger_state::logic::threads::artifacts::group_artifact_versions(
        ctx.state
            .artifacts
            .iter()
            .filter(|artifact| artifact.task_id == task.id),
    )
    .len();
    (count > 0).then(|| {
        Element::row(roger_core::Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 10.0))
                    .shrink(0.0),
            )
            .child(
                button(
                    "request-artifacts",
                    format!("Artifacts ({count})"),
                    ButtonVariant::Ghost,
                    Some(IconKind::Layers),
                    UiAction::OpenInspector {
                        task_id: task.id.clone(),
                        tab: InspectorTab::Artifacts,
                    },
                    ctx.is_hovered("request-artifacts"),
                    ctx.is_focused("request-artifacts"),
                    ctx.tokens,
                )
                .with_tooltip("Inspect every artifact produced by this thread"),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{AccentName, ThemeMode};

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "needs the macOS system fonts")]
    fn slack_approval_head_stays_single_line_at_1440_and_wraps_at_1100() {
        let tokens = crate::resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let widths = [
            12.0 + measure_head_text("Approval", FontKind::Sans, 11.0, FontWeight::SemiBold),
            measure_head_text(
                "Post release readiness update for receipt VAT fix",
                FontKind::Sans,
                11.0,
                FontWeight::Medium,
            )
            .min(262.0),
            measure_head_text("RETD-70", FontKind::Mono, 11.0, FontWeight::Medium),
            measure_head_text("returns-desk", FontKind::Sans, 11.0, FontWeight::Regular),
            15.0 + measure_head_text("roger/r3-70", FontKind::Mono, 11.0, FontWeight::Regular),
            measure_head_text(
                "Claude Opus 5.6 (High)",
                FontKind::Sans,
                11.0,
                FontWeight::Regular,
            ),
        ];
        let make = || {
            widths
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    let el = Element::container(Role::Region);
                    if i == 0 {
                        HeadItem::without_sep(el, w)
                    } else {
                        HeadItem::new(el, w)
                    }
                })
                .collect()
        };
        let pos = measure_head_text("2 / 7", FontKind::Mono, 11.0, FontWeight::Regular) + 12.0;
        let wide = wrap_head_items(make(), 774.0 - pos, &tokens);
        assert_eq!(wide.style.direction, roger_layout::Direction::Row);
        let narrow = wrap_head_items(make(), 520.0 - pos, &tokens);
        assert_eq!(narrow.style.direction, roger_layout::Direction::Column);
    }

    fn demo_worker() -> roger_protocol::WorkerNodeView {
        roger_protocol::WorkerNodeView {
            id: "worker_omarchy".to_string(),
            name: "omarchy".to_string(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            max_slots_override: Some(4),
            ..Default::default()
        }
    }

    fn click_action(frame: &roger_core::FrameOutput, test_id: &str) -> UiAction {
        let node = frame
            .ui_tree
            .find_by_test_id(test_id)
            .unwrap_or_else(|| panic!("missing test_id {test_id}"));
        let center = roger_core::Point::new(
            node.bounds.x + node.bounds.width * 0.5,
            node.bounds.y + node.bounds.height * 0.5,
        );
        frame
            .hit_test(center)
            .and_then(|hit| hit.action.clone())
            .unwrap_or_else(|| panic!("missing hit_test action for {test_id}"))
    }

    #[test]
    fn card_header_machine_label_opens_picker_and_updates_task_node() {
        use crate::{render_view_with, ViewMode};
        use roger_core::{AccentName, CanvasMode, Size};
        use roger_kit::Interaction;
        use roger_state::AppState;
        use roger_tokens::TokenBundle;

        let mut state = AppState::demo();
        state.workers.push(demo_worker());
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(0));
        let active_task_id = state.deck_cards()[0].task_id.clone();
        if let Some(task) = state.tasks.iter_mut().find(|t| t.id == active_task_id) {
            task.node_id = Some("worker_omarchy".to_string());
            task.node_name = Some("omarchy".to_string());
        }

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let mut ui = Interaction::default();
        let viewport = Size::new(1440.0, 900.0);

        let frame = render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let chip = frame
            .ui_tree
            .find_by_test_id(CARD_NODE_CHIP)
            .expect("card header should render clickable machine chip");
        assert_eq!(chip.role, Role::Button);
        assert_eq!(chip.label, "Execution machine: omarchy");

        match click_action(&frame, CARD_NODE_CHIP) {
            UiAction::Ui(cmd) => ui.command(cmd, &frame),
            other => panic!("expected TogglePopover, got {other:?}"),
        }

        let open_frame =
            render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        assert!(open_frame.ui_tree.find_by_test_id("card-node-opt-auto").is_some());
        assert!(open_frame.ui_tree.find_by_test_id("card-node-opt-local").is_some());
        assert!(open_frame
            .ui_tree
            .find_by_test_id("card-node-opt-worker_omarchy")
            .is_some());

        let action = click_action(&open_frame, "card-node-opt-local");
        state.apply_action(action);
        ui.command(
            UiCommand::ClosePopover {
                id: CARD_NODE_MENU.to_string(),
            },
            &open_frame,
        );

        let updated = state.task_by_id(&active_task_id).unwrap();
        assert_eq!(updated.requested_node_id.as_deref(), Some("local"));

        let after_frame =
            render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let after_chip = after_frame.ui_tree.find_by_test_id(CARD_NODE_CHIP).unwrap();
        assert_eq!(after_chip.label, "Execution machine: This Mac");
    }

    #[test]
    fn suggestion_and_thread_proposal_cards_configure_target_machine() {
        use crate::{render_view_with, ViewMode};
        use roger_core::{AccentName, CanvasMode, ChatsAction, Size};
        use roger_kit::Interaction;
        use roger_state::logic::review::followup::{build_followup_requests, FollowupDraft};
        use roger_state::AppState;
        use roger_tokens::TokenBundle;

        let mut state = AppState::demo();
        state.workers.push(demo_worker());
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));

        let audit_idx = state
            .deck_cards()
            .iter()
            .position(|c| {
                state
                    .task_by_id(&c.task_id)
                    .is_some_and(|t| !t.suggested_actions.is_empty())
            })
            .expect("demo should have a review card with suggested_actions");
        state.apply_action(UiAction::SelectDeckIndex(audit_idx));
        let audit_task_id = state.deck_cards()[audit_idx].task_id.clone();

        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let mut ui = Interaction::default();
        let viewport = Size::new(1440.0, 900.0);

        let frame = render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let initial_review_chip = frame
            .ui_tree
            .find_by_test_id("audit-target-node-chip")
            .expect("review suggestions should render machine selector");
        assert_eq!(initial_review_chip.label, "Target machine: omarchy");
        match click_action(&frame, "audit-target-node-chip") {
            UiAction::Ui(cmd) => ui.command(cmd, &frame),
            other => panic!("expected TogglePopover, got {other:?}"),
        }
        let open_frame =
            render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let pick_local = click_action(&open_frame, "audit-target-node-opt-local");
        state.apply_action(pick_local);
        ui.command(
            UiCommand::ClosePopover {
                id: "review-node-menu".to_string(),
            },
            &open_frame,
        );

        let audit_task = state.task_by_id(&audit_task_id).unwrap();
        assert_eq!(state.review_target_node(audit_task), Some("local"));
        let selected: Vec<_> = audit_task.suggested_actions.iter().take(1).collect();
        let reqs = build_followup_requests(FollowupDraft {
            selected_actions: &selected,
            target_node_id: state.review_target_node(audit_task),
            ..Default::default()
        });
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].requested_node_id.as_deref(), Some("local"));

        state.apply_action(ChatsAction::SetStandaloneOpen(true).into());
        let chat_frame =
            render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let initial_prop_btn = chat_frame
            .ui_tree
            .find_by_test_id("proposal-node-btn-tprop_demo_1")
            .expect("thread proposal card should render routed machine chip");
        assert_eq!(initial_prop_btn.label, "Execution machine: omarchy");

        match click_action(&chat_frame, "proposal-node-btn-tprop_demo_1") {
            UiAction::Ui(cmd) => ui.command(cmd, &chat_frame),
            other => panic!("expected TogglePopover, got {other:?}"),
        }
        let open_prop_frame =
            render_view_with(&state, &tokens, viewport, ViewMode::Main, 0.0, &ui, 0, &engine);
        let prop_local_action =
            click_action(&open_prop_frame, "proposal-node-opt-tprop_demo_1-local");
        state.apply_action(prop_local_action);
        ui.command(
            UiCommand::ClosePopover {
                id: "proposal-node-menu-tprop_demo_1".to_string(),
            },
            &open_prop_frame,
        );

        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_1")
                .unwrap()
                .requested_node_id
                .as_deref(),
            Some("local")
        );

        state.apply_action(
            ChatsAction::StartThreadProposal {
                proposal_id: "tprop_demo_1".to_string(),
            }
            .into(),
        );
        let spawned_id = state
            .find_thread_proposal("tprop_demo_1")
            .unwrap()
            .spawned_task_id
            .clone()
            .unwrap();
        let spawned = state.task_by_id(&spawned_id).unwrap();
        assert_eq!(spawned.requested_node_id.as_deref(), Some("local"));

        state.apply_action(
            ChatsAction::StartThreadProposal {
                proposal_id: "tprop_demo_2".to_string(),
            }
            .into(),
        );
        let routed_spawned_id = state
            .find_thread_proposal("tprop_demo_2")
            .unwrap()
            .spawned_task_id
            .clone()
            .unwrap();
        let routed_spawned = state.task_by_id(&routed_spawned_id).unwrap();
        assert_eq!(
            routed_spawned.requested_node_id.as_deref(),
            Some("worker_omarchy")
        );
    }
}
