use super::{press, tag, Press};
use crate::features::settings::widgets::switch_sm_animated;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, Edges, FontWeight, IconKind, LinearAction, NativeAction, Role, Shadow,
    UiAction, WaveSection,
};
use roger_kit::{
    divider, label, mono_line, paragraph, scroll_area, split_wrapping_row, wrapping_row,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{TicketWaveCandidate, TicketWaveResponse};
use roger_state::features::linear::{wave_groups, WaveCard};

// why: the launcher stays usable under the card.
const ABOVE_LAUNCHER: f32 = 112.0;
const MAX_WIDTH: f32 = 820.0;
pub const AUTOPILOT_HINT: &str =
    "Automatically pull and queue ready Linear tickets as compute slots open up.";

pub(super) fn overlay(ctx: &RenderCtx<'_>) -> Element {
    Element::column(Role::Region)
        .with_test_id("ticket-wave-overlay")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::new(
                    Some(0.0),
                    Some(0.0),
                    Some(ABOVE_LAUNCHER),
                    Some(0.0),
                ))
                .p(16.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(ctx.tokens.bg_chat.with_alpha(0.72))
        .child(card(ctx))
}

fn card(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let wave = &state.features.linear.wave;
    let width = (ctx.viewport.width - 32.0).min(MAX_WIDTH);
    let height = (ctx.viewport.height - ABOVE_LAUNCHER - 80.0).max(240.0);
    Element::column(Role::Dialog)
        .with_test_id("ticket-wave-card")
        .with_label("Suggested Linear wave")
        .with_style(
            LayoutStyle::column()
                .w(width)
                .max_h(height)
                .shrink(1.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
        .on_escape(LinearAction::CloseWave.into())
        .child(head(ctx, wave))
        .child(divider(tokens))
        .child(body(ctx, wave))
        .child(divider(tokens))
        .child(foot(ctx, wave))
}

fn head(ctx: &RenderCtx<'_>, wave: &WaveCard) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let reading = state.compute_reading();
    let (slots, full) = match reading.as_ref() {
        Some(compute) => (
            format!(
                "{}/{} slots",
                compute.active_tasks, compute.max_concurrent_tasks
            ),
            compute.max_concurrent_tasks > 0 && compute.active_tasks >= compute.max_concurrent_tasks as usize,
        ),
        None => ("— slots".to_string(), false),
    };
    let (ink, background) = if full {
        (tokens.warning, tokens.warning.with_alpha(0.14))
    } else {
        (tokens.text_secondary, tokens.bg_surface_active)
    };
    let autopilot = state.perf_auto_pilot;
    let switch = Element::row(Role::Switch)
        .with_test_id("ticket-wave-autopilot")
        .with_label("Ticket Manager Auto-pilot")
        .with_tooltip(AUTOPILOT_HINT)
        .with_checked(Some(autopilot))
        .with_action(UiAction::ToggleSettingBool("perf_auto_pilot".into()))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(8.0)
        .child(switch_sm_animated(ctx.ui, "ticket-wave-autopilot", autopilot, tokens));

    let loading = wave.manager.is_loading;
    let mut refresh = Element::row(Role::Button)
        .with_test_id("ticket-wave-refresh")
        .with_label("Refresh suggested Linear waves")
        .with_disabled(loading)
        .with_focusable(!loading)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(
            IconKind::Refresh,
            if loading {
                tokens.accent_text
            } else {
                tokens.text_muted
            },
            12.0,
        ));
    if !loading {
        refresh = refresh.with_action(LinearAction::RefreshWave.into());
    }
    if ctx.is_hovered("ticket-wave-refresh") {
        refresh = refresh.with_background(tokens.bg_surface_hover);
    }

    let left = wrapping_row(8.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.spark)
                .with_radius(3.0),
        )
        .child(label(
            "Ticket Manager",
            11.0,
            FontWeight::SemiBold,
            tokens.text_primary,
        ))
        .child(tag(slots, ink, background));
    let right = wrapping_row(6.0)
        .child(label(
            "Auto-pilot",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(switch)
        .child(refresh);
    let mut header = split_wrapping_row(8.0).child(left).child(right);
    header.style = header.style.px(20.0).py(10.0).shrink(0.0);
    header
}

fn empty(ctx: &RenderCtx<'_>, text: &str) -> Element {
    Element::row(Role::Region)
        .with_test_id("ticket-wave-empty")
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .px(12.0)
                .py(20.0)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, ctx.tokens.border_medium))
        .with_radius(ctx.tokens.radius_md)
        .child(
            paragraph(text, 12.0, ctx.tokens.text_muted, 1.4)
                .with_style(LayoutStyle::default().shrink(1.0).min_w(0.0)),
        )
}

fn body(ctx: &RenderCtx<'_>, card: &WaveCard) -> Element {
    let tokens = ctx.tokens;
    let manager = &card.manager;
    let wave = manager.wave.as_ref();
    let mut title = split_wrapping_row(8.0)
        .with_role(Role::Heading)
        .with_label("Suggested Linear wave")
        .child(label(
            "Suggested Linear wave",
            15.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));
    title.style = title.style.align(Align::End).shrink(0.0);
    if wave.is_some_and(|wave| wave.truncated) {
        title = title.child(label(
            "Showing top issues (list truncated)",
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    let mut body = scroll_area(ctx.ui, "ticket-wave-body", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(14.0, 20.0, 16.0, 20.0))
                .gap(14.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(title);
    if let Some(error) = &manager.error {
        body = body.child(
            Element::row(Role::Alert)
                .with_test_id("ticket-wave-error")
                .with_label(error.clone())
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .p(8.0)
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.danger.with_alpha(0.1))
                .with_border(Border::new(1.0, tokens.danger.with_alpha(0.4)))
                .with_radius(tokens.radius_md)
                .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 13.0))
                .child(paragraph(error, 11.0, tokens.danger, 1.4)),
        );
    }
    match wave {
        None if manager.is_loading => body.child(
            Element::row(Role::Region)
                .with_test_id("ticket-wave-empty")
                .with_label("Analyzing Linear dependencies and open threads…")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .py(28.0)
                        .gap(8.0)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(Element::icon(IconKind::Loader2, tokens.text_muted, 14.0))
                .child(
                    paragraph(
                        "Analyzing Linear dependencies and open threads…",
                        12.0,
                        tokens.text_muted,
                        1.4,
                    )
                    .with_style(LayoutStyle::default().shrink(1.0).min_w(0.0)),
                ),
        ),
        None => body,
        Some(wave) if !wave.configured => body.child(empty(
            ctx,
            "Connect Linear in Settings to generate suggested ticket waves.",
        )),
        Some(wave) if wave.candidates.is_empty() => body.child(empty(
            ctx,
            "No open Linear tickets available to queue right now.",
        )),
        Some(wave) => body.children(groups(ctx, card, wave)),
    }
}

fn group_head(ctx: &RenderCtx<'_>, title: &str, count: usize) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Heading)
        .with_label(format!("{title}, {count}"))
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
        .child(label(
            title,
            11.0,
            FontWeight::SemiBold,
            tokens.text_secondary,
        ))
        .child(tag(
            count.to_string(),
            tokens.text_muted,
            tokens.bg_surface_active,
        ))
}

fn checkbox(ctx: &RenderCtx<'_>, checked: bool) -> Element {
    let tokens = ctx.tokens;
    let mut square = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(14.0)
                .h(14.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(3.0)
        .with_border(Border::new(
            1.0,
            if checked {
                tokens.accent_color
            } else {
                tokens.border_strong
            },
        ));
    if checked {
        square = square
            .with_background(tokens.accent_color)
            .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0));
    }
    square
}

fn pills(ctx: &RenderCtx<'_>, item: &TicketWaveCandidate, chained: bool) -> Element {
    let tokens = ctx.tokens;
    let plain = (tokens.text_secondary, tokens.bg_surface_active);
    let mut row = wrapping_row(6.0);
    row.style = row.style.w_full();
    if chained && !item.blocked_by_keys.is_empty() {
        let text = format!("waits for {}", item.blocked_by_keys.join(", "));
        row = row.child(tag(text, tokens.text_muted, plain.1));
    }
    if !chained && (1..=4).contains(&item.priority) && !item.priority_label.is_empty() {
        let (ink, background) = match item.priority {
            1 => (tokens.danger, tokens.danger.with_alpha(0.14)),
            2 => (tokens.warning, tokens.warning.with_alpha(0.14)),
            _ => plain,
        };
        row = row.child(tag(item.priority_label.clone(), ink, background));
    }
    let related_badge = || {
        Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .h(16.0)
                    .px(5.0)
                    .gap(3.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.accent_soft)
            .with_radius(4.0)
            .child(Element::icon(IconKind::Link2, tokens.accent_text, 9.0))
            .child(label("related", 10.0, FontWeight::Medium, tokens.accent_text))
    };
    let repo_badge = |repo: &str| {
        Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .h(16.0)
                    .px(5.0)
                    .gap(3.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_background(plain.1)
            .with_radius(4.0)
            .child(Element::icon(IconKind::GitBranch, plain.0, 9.0))
            .child(label(repo, 10.0, FontWeight::Medium, plain.0).ellipsis())
    };
    if chained {
        if item.related_cluster_id.is_some() {
            row = row.child(related_badge());
        }
        if let Some(repo) = item.target_project_name.as_deref() {
            row = row.child(repo_badge(repo));
        }
    } else {
        if let Some(repo) = item.target_project_name.as_deref() {
            row = row.child(repo_badge(repo));
        }
        if item.unblock_count > 0 {
            row = row.child(tag(
                format!("unblocks {}", item.unblock_count),
                tokens.success,
                tokens.success.with_alpha(0.14),
            ));
        }
        if item.related_cluster_id.is_some() {
            row = row.child(related_badge());
        }
    }
    if item.cycle_warning {
        row = row.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .h(16.0)
                        .px(5.0)
                        .gap(3.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.warning.with_alpha(0.14))
                .with_radius(4.0)
                .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 9.0))
                .child(label("cycle", 10.0, FontWeight::Medium, tokens.warning)),
        );
    }
    row
}

fn ticket(
    ctx: &RenderCtx<'_>,
    card: &WaveCard,
    item: &TicketWaveCandidate,
    chained: bool,
) -> Element {
    let tokens = ctx.tokens;
    let checked = card.selected.contains(&item.identifier);
    let spawning = card.manager.is_spawning;
    let id = format!("ticket-wave-item-{}", item.identifier.to_ascii_lowercase());
    let mut top = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .align(Align::Center),
    );
    if chained {
        top = top.child(
            mono_line(format!("W{}", item.wave), 10.0, tokens.accent_text)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    top = top
        .child(
            mono_line(&item.identifier, 11.0, tokens.text_secondary)
                .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(
            label(
                &item.title,
                12.0,
                FontWeight::Medium,
                tokens.text_primary,
            )
            .ellipsis(),
        );
    let mut choose = Element::row(Role::Switch)
        .with_test_id(id.clone())
        .with_label(format!("{} {}", item.identifier, item.title))
        .with_checked(Some(checked))
        .with_disabled(spawning)
        .with_focusable(!spawning)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .px(9.0)
                .py(7.0)
                .gap(8.0)
                .align(Align::Start)
                .clip(),
        )
        .child(checkbox(ctx, checked))
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .gap(4.0),
                )
                .child(top)
                .child(pills(ctx, item, chained)),
        );
    if !spawning {
        choose = choose.with_action(LinearAction::ToggleTicket(item.identifier.clone()).into());
    }
    let (border, background) = if checked {
        (tokens.accent_border, tokens.accent_soft)
    } else if ctx.is_hovered(&id) {
        (tokens.border_medium, tokens.bg_surface_hover)
    } else {
        (tokens.border_subtle, tokens.bg_chat.with_alpha(0.55))
    };
    let mut row = Element::row(Role::ListItem)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).shrink(0.0))
        .with_border(Border::new(1.0, border))
        .with_background(background)
        .with_radius(tokens.radius_md)
        .child(choose);
    if !item.url.is_empty() {
        row = row.child(external(ctx, item));
    }
    row
}

fn external(ctx: &RenderCtx<'_>, item: &TicketWaveCandidate) -> Element {
    let tokens = ctx.tokens;
    let id = format!("ticket-wave-open-{}", item.identifier.to_ascii_lowercase());
    let name = format!("Open {} in Linear", item.identifier);
    let mut button = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(name.clone())
        .with_tooltip(name)
        .with_action(UiAction::Native(NativeAction::OpenExternal(
            item.url.clone(),
        )))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(
            IconKind::ExternalLink,
            tokens.text_muted,
            12.0,
        ));
    if ctx.is_hovered(&id) {
        button = button.with_background(tokens.bg_surface_active);
    }
    button
}

fn disclosure(
    ctx: &RenderCtx<'_>,
    section: WaveSection,
    title: &str,
    count: usize,
    open: bool,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("ticket-wave-{section:?}").to_ascii_lowercase();
    let mut summary = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(format!("{title}, {count}"))
        .with_checked(Some(open))
        .with_action(LinearAction::ToggleWaveSection(section).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_md)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(ctx.rotated_icon(
            format!("ticket-wave-chev:{id}"),
            IconKind::ChevronDown,
            tokens.text_muted,
            12.0,
            if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            },
            100,
        ))
        .child(label(title, 11.0, FontWeight::Medium, tokens.text_muted))
        .child(tag(
            count.to_string(),
            tokens.text_muted,
            tokens.bg_surface_active,
        ));
    if ctx.is_hovered(&id) {
        summary = summary.with_background(tokens.bg_surface_hover);
    }
    summary
}

fn held_row(ctx: &RenderCtx<'_>, card: &WaveCard, item: &TicketWaveCandidate) -> Element {
    let tokens = ctx.tokens;
    let checked = card.extra.contains(&item.identifier);
    let spawning = card.manager.is_spawning;
    let open = item.active_thread_ids.len();
    let id = format!("ticket-wave-extra-{}", item.identifier.to_ascii_lowercase());
    let mut allow = Element::row(Role::Switch)
        .with_test_id(id)
        .with_label(format!("Allow extra thread for {}", item.identifier))
        .with_checked(Some(checked))
        .with_disabled(spawning)
        .with_focusable(!spawning)
        .with_cursor(CursorKind::Pointer)
        .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
        .child(checkbox(ctx, checked))
        .child(label(
            "Allow extra thread",
            10.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ));
    if !spawning {
        allow = allow.with_action(LinearAction::ToggleExtraThread(item.identifier.clone()).into());
    }
    let info = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0)
                .clip(),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center),
                )
                .child(
                    mono_line(&item.identifier, 11.0, tokens.text_secondary)
                        .with_style(LayoutStyle::default().shrink(0.0)),
                )
                .child(
                    label(
                        &item.title,
                        11.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    )
                    .ellipsis(),
                ),
        )
        .child(label(
            format!(
                "{open} open {}",
                if open == 1 { "thread" } else { "threads" }
            ),
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    let mut row = Element::row(Role::ListItem)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(7.0)
                .py(5.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.0,
            if checked {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_sm)
        .child(info)
        .child(allow);
    if checked {
        row = row.with_background(tokens.accent_soft);
    }
    row
}

fn blocked_row(ctx: &RenderCtx<'_>, item: &TicketWaveCandidate) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::ListItem)
        .with_label(format!("{} {}", item.identifier, item.title))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .px(7.0)
                .py(5.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(
            mono_line(&item.identifier, 11.0, tokens.text_secondary)
                .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(
            label(
                &item.title,
                11.0,
                FontWeight::Regular,
                tokens.text_secondary,
            )
            .ellipsis(),
        );
    if !item.blocked_by_keys.is_empty() {
        row = row.child(tag(
            format!("blocked by {}", item.blocked_by_keys.join(", ")),
            tokens.text_muted,
            tokens.bg_surface_active,
        ));
    }
    row
}

fn section(name: &str) -> Element {
    Element::column(Role::List)
        .with_label(name)
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
}

fn groups(ctx: &RenderCtx<'_>, card: &WaveCard, wave: &TicketWaveResponse) -> Vec<Element> {
    let tokens = ctx.tokens;
    let groups = wave_groups(wave);
    let mut ready = section("Wave 0 ready now").child(group_head(
        ctx,
        "Wave 0 · Ready now",
        groups.ready.len(),
    ));
    if groups.ready.is_empty() {
        ready = ready.child(label(
            "No unblocked tickets ready to start immediately.",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    ready = ready.children(
        groups
            .ready
            .iter()
            .map(|item| ticket(ctx, card, item, false)),
    );
    let mut parts = vec![ready];
    if !groups.chained.is_empty() {
        parts.push(
            section("Wave 1 and later auto-chained")
                .child(group_head(
                    ctx,
                    "Wave 1+ · Auto-chained",
                    groups.chained.len(),
                ))
                .children(
                    groups
                        .chained
                        .iter()
                        .map(|item| ticket(ctx, card, item, true)),
                ),
        );
    }
    if !groups.blocked.is_empty() {
        let mut blocked = section("Blocked in Linear").child(disclosure(
            ctx,
            WaveSection::Blocked,
            "Blocked in Linear",
            groups.blocked.len(),
            card.blocked_open,
        ));
        if card.blocked_open {
            blocked = blocked.children(groups.blocked.iter().map(|item| blocked_row(ctx, item)));
        }
        parts.push(blocked);
    }
    if !groups.held.is_empty() {
        // why: a ticked ticket must never be hidden from the person about to start it.
        let open = card.held_open
            || groups
                .held
                .iter()
                .any(|item| card.extra.contains(&item.identifier));
        let mut held = section("Held by open threads").child(disclosure(
            ctx,
            WaveSection::Held,
            "Held by open threads",
            groups.held.len(),
            open,
        ));
        if open {
            held = held.children(groups.held.iter().map(|item| held_row(ctx, card, item)));
        }
        parts.push(held);
    }
    let serialize = card.serialize_related;
    let mut related = Element::row(Role::Switch)
        .with_test_id("ticket-wave-serialize")
        .with_label("Serialize related tickets in same repo")
        .with_checked(Some(serialize))
        .with_disabled(card.manager.is_spawning)
        .with_focusable(!card.manager.is_spawning)
        .with_cursor(CursorKind::Pointer)
        .with_style(LayoutStyle::row().gap(7.0).align(Align::Center).shrink(0.0))
        .child(checkbox(ctx, serialize))
        .child(Element::icon(IconKind::Layers, tokens.text_secondary, 12.0))
        .child(label(
            "Serialize related tickets in same repo",
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));
    if !card.manager.is_spawning {
        related = related.with_action(LinearAction::ToggleSerializeRelated.into());
    }
    parts.push(Element::row(Role::Region).child(related));
    parts
}

fn foot(ctx: &RenderCtx<'_>, card: &WaveCard) -> Element {
    let items = ctx.state.wave_spawn_items();
    let spawning = card.manager.is_spawning;
    let count = items.len();
    let text = match count {
        _ if spawning => "Queueing…".to_string(),
        0 => "Select tickets".to_string(),
        1 => "Queue 1 ticket".to_string(),
        _ => format!("Queue {count} tickets"),
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(20.0)
                .py(10.0)
                .gap(8.0)
                .justify(Justify::End)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(press(
            ctx,
            Press {
                id: "ticket-wave-dismiss",
                name: "Dismiss",
                text: "Dismiss",
                icon: None,
                primary: false,
                disabled: spawning,
                action: LinearAction::CloseWave,
            },
        ))
        .child(press(
            ctx,
            Press {
                id: "ticket-wave-queue",
                name: &text,
                text: &text,
                icon: None,
                primary: true,
                disabled: spawning || count == 0,
                action: LinearAction::QueueWave {
                    items,
                    serialize_related: card.serialize_related,
                },
            },
        ))
}
