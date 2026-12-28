use super::head::{head_text_style, meta_sep};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind,
    ResolvedTokens, Role, TextAlign, TextStyle, ThemeMode, Wave,
};
use roger_kit::{label, spacer};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_state::features::cards::catch_up::{
    card_supports_catch_up, CardCatchUpEntry, CatchUpNeedTone,
};
use roger_state::DeckCard;

const HEAD_BTN_ID: &str = "card-catch-up-btn";
const HEAD_BTN_SIZE: f32 = 22.0;
const CLOSE_BTN_ID: &str = "catch-up-close";
const REFRESH_BTN_ID: &str = "catch-up-refresh";
const MOTION_MS: u32 = 160;
const EST_BLOCK_H: f32 = 148.0;

pub(crate) fn catch_up_head_button(ctx: &RenderCtx<'_>, task_id: &str) -> (Element, f32) {
    let tokens = ctx.tokens;
    let open = ctx
        .state
        .card_catch_up(task_id)
        .is_some_and(|entry| entry.open);
    let hovered = ctx.is_hovered(HEAD_BTN_ID);
    let focused = ctx.is_focused(HEAD_BTN_ID);
    let lit = open || hovered || focused;
    let fg = if lit {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let bg = if hovered || open {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered || open {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };

    let width = HEAD_BTN_SIZE;

    let el = Element::row(Role::Button)
        .with_test_id(HEAD_BTN_ID)
        .with_label("Catch up")
        .with_tooltip(if open {
            "Hide catch-up for this thread"
        } else {
            "Show a short catch-up for this thread"
        })
        .with_selected(open)
        .with_action(CardsAction::OpenCatchUp(task_id.to_string()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(HEAD_BTN_SIZE)
                .h(HEAD_BTN_SIZE)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(5.0)
        .child(Element::icon(IconKind::History, fg, 13.0));
    (el, width)
}

pub(crate) fn catch_up_block(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    catch_up_block_with_inset(ctx, card, Edges::all(0.0))
}

pub(crate) fn catch_up_block_padded(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    catch_up_block_with_inset(ctx, card, Edges::new(14.0, 22.0, 0.0, 22.0))
}

fn catch_up_block_with_inset(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    inset: Edges,
) -> Option<Element> {
    if !card_supports_catch_up(card.kind) {
        return None;
    }
    let entry = ctx.state.card_catch_up(&card.task_id);
    let open = entry.is_some_and(|e| e.open);
    let motion_key = format!("card-catch-up:{}", card.task_id);
    let target = if open { 1.0 } else { 0.0 };
    let open_t = ctx.ui.motion.value(&motion_key, target);

    if !open && open_t <= 0.01 {
        return None;
    }

    let strip = build_strip(ctx, card, entry);
    let mut style = LayoutStyle::column().w_full().padding(inset).shrink(0.0);
    if open_t < 0.999 {
        style = style.max_h((EST_BLOCK_H * open_t).max(0.0)).clip();
    }
    let mut wrapper = Element::column(Role::Region)
        .with_style(style)
        .with_motion(motion_key, target, target, MOTION_MS, Ease::Out)
        .child(strip);
    if open_t < 0.999 {
        wrapper = wrapper.with_effects(open_t.clamp(0.0, 1.0), 0.0, 0.0);
    }
    Some(wrapper)
}

fn build_strip(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    entry: Option<&CardCatchUpEntry>,
) -> Element {
    let tokens = ctx.tokens;
    let last_seen = entry.and_then(|e| ctx.state.catch_up_last_seen_label(e));
    let updated_since = entry.is_some_and(|e| e.updated_since);
    let loading = entry.is_none_or(|e| e.loading || e.content.is_none());

    let mut header = Element::row(Role::Region)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(7.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                "Catch up",
                head_text_style(FontKind::Sans, FontWeight::SemiBold, tokens.text_secondary),
            )
            .with_letter_spacing_em(0.02),
        );

    if let Some(last_seen_text) = last_seen {
        header = header.child(meta_sep(tokens)).child(
            Element::text(
                last_seen_text,
                head_text_style(FontKind::Sans, FontWeight::Regular, tokens.text_muted),
            )
            .with_test_id("catch-up-last-seen"),
        );
    }

    header = header.child(spacer());

    if updated_since {
        header = header
            .child(
                Element::text(
                    "Updated since",
                    head_text_style(FontKind::Sans, FontWeight::Medium, tokens.warning),
                )
                .with_test_id("catch-up-updated"),
            )
            .child(refresh_button(ctx, &card.task_id));
    }

    header = header.child(close_button(ctx, &card.task_id));

    let body = if loading {
        skeleton_body(ctx)
    } else if let Some(content) = entry.and_then(|e| e.content.as_ref()) {
        let outcome_pending = matches!(card.kind, roger_state::DeckCardKind::Review | roger_state::DeckCardKind::Audit)
            && ctx
                .state
                .task_by_id(&card.task_id)
                .is_some_and(|task| ctx.state.review_outcome_pending(task));
        loaded_body(tokens, content, !outcome_pending)
    } else {
        skeleton_body(ctx)
    };

    let need = ctx.state.compute_catch_up_needs(card);
    let dot_color = match need.tone {
        CatchUpNeedTone::Success => tokens.success,
        CatchUpNeedTone::Warning => tokens.warning,
        CatchUpNeedTone::Accent => tokens.accent_text,
        CatchUpNeedTone::Danger => tokens.danger,
    };
    let needs_row = Element::row(Role::Region)
        .with_test_id("catch-up-needs")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                .align(Align::Center)
                .gap(7.0)
                .shrink(0.0),
        )
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(
            Element::text(
                need.text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.0,
                    weight: FontWeight::Medium,
                    line_height: 1.4,
                    color: tokens.text_primary,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        );

    Element::column(Role::Region)
        .with_test_id("card-catch-up")
        .with_label("Catch up")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(14.0, 10.0))
                .gap(5.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(header)
        .child(body)
        .child(needs_row)
}

fn loaded_body(
    tokens: &ResolvedTokens,
    content: &roger_protocol::ThreadCatchUp,
    show_points: bool,
) -> Element {
    let mut col = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .min_h(70.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            Element::text(
                content.purpose.as_str(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 12.5,
                    weight: FontWeight::Medium,
                    line_height: 1.42,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_test_id("catch-up-purpose"),
        );

    if show_points && !content.points.is_empty() {
        let mut list = Element::column(Role::List)
            .with_test_id("catch-up-points")
            .with_label("Catch-up points")
            .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0));
        for point in content.points.iter().take(3) {
            let row = Element::row(Role::ListItem)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .align(Align::Start)
                        .gap(8.0)
                        .shrink(0.0),
                )
                .child(
                    Element::container(Role::Region)
                        .with_style(
                            LayoutStyle::default()
                                .w(4.0)
                                .h(4.0)
                                .margin(Edges::new(6.5, 0.0, 0.0, 0.0))
                                .shrink(0.0),
                        )
                        .with_background(tokens.text_muted.with_alpha(0.6))
                        .with_radius(2.0),
                )
                .child(
                    Element::text(
                        point.text.as_str(),
                        TextStyle {
                            font: FontKind::Sans,
                            size: 12.0,
                            weight: FontWeight::Regular,
                            line_height: 1.42,
                            color: tokens.text_secondary,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                    )
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                );
            list = list.child(row);
        }
        col = col.child(list);
    }

    col
}

fn skeleton_body(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let wave = Wave::skeleton();
    let resting = if ctx.ui.motion.reduced { wave.mid } else { 1.0 };
    let base_fill = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.09 * resting),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.08 * resting),
    };
    let dot_fill = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.14 * resting),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.14 * resting),
    };

    let bar = |pct: f32, height: f32| {
        let mut style = LayoutStyle::default().h(height).shrink(0.0);
        style.width = Dim::Percent(pct);
        ctx.pulsing(
            Element::container(Role::Region)
                .with_style(style)
                .with_background(base_fill)
                .with_radius(4.0),
            wave,
        )
    };

    let purpose_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(17.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(bar(68.0, 10.0));

    let mut points = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0));
    for pct in [86.0_f32, 74.0, 56.0] {
        let row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(15.0)
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(ctx.pulsing(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(4.0).h(4.0).shrink(0.0))
                    .with_background(dot_fill)
                    .with_radius(2.0),
                wave,
            ))
            .child(bar(pct, 9.0));
        points = points.child(row);
    }

    Element::column(Role::Region)
        .with_test_id("catch-up-skeleton")
        .with_label("Writing catch-up")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .min_h(70.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .child(purpose_row)
        .child(points)
}

fn refresh_button(ctx: &RenderCtx<'_>, task_id: &str) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(REFRESH_BTN_ID);
    let focused = ctx.is_focused(REFRESH_BTN_ID);
    let lit = hovered || focused;
    let fg = if lit {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Button)
        .with_test_id(REFRESH_BTN_ID)
        .with_label("Refresh catch-up")
        .with_action(CardsAction::RefreshCatchUp(task_id.to_string()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 2.0))
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(5.0)
        .child(Element::icon(IconKind::Refresh, fg, 10.5))
        .child(label("Refresh", 11.0, FontWeight::Medium, fg))
}

fn close_button(ctx: &RenderCtx<'_>, task_id: &str) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(CLOSE_BTN_ID);
    let focused = ctx.is_focused(CLOSE_BTN_ID);
    let fg = if hovered || focused {
        tokens.text_strong
    } else {
        tokens.text_muted
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_subtle
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Button)
        .with_test_id(CLOSE_BTN_ID)
        .with_label("Close catch-up")
        .with_tooltip("Close catch-up")
        .with_action(CardsAction::CloseCatchUp(task_id.to_string()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(20.0)
                .h(20.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(5.0)
        .child(Element::icon(IconKind::X, fg, 11.5))
}

#[cfg(test)]
mod tests {
    use roger_core::{AccentName, CanvasMode, Size, ThemeMode, ViewMode};
    use roger_protocol::{CatchUpPoint, CatchUpSource, ThreadCatchUp};
    use roger_state::features::cards::catch_up::CardCatchUpEntry;
    use roger_state::AppState;

    fn frame(state: &AppState) -> roger_core::FrameOutput {
        let tokens = crate::resolve_embedded_tokens(ThemeMode::Dark, AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        crate::render_view(
            state,
            &tokens,
            Size::new(1440.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            0,
            &fonts,
        )
    }

    #[test]
    fn skeleton_and_loaded_catch_up_hold_stable_height() {
        let mut state = AppState::demo();
        state.canvas_mode = CanvasMode::Cards;
        let card = state.selected_deck_card().unwrap();
        let task_id = card.task_id.clone();
        let since = state.now_ms - 3 * 3_600_000;

        state.features.cards.catch_up.entries.insert(
            task_id.clone(),
            CardCatchUpEntry {
                open: true,
                loading: true,
                since_ms: Some(since),
                updated_since: false,
                content: None,
                requested_at_ms: Some(state.now_ms),
            },
        );
        let loading_frame = frame(&state);
        let skel_box = loading_frame
            .ui_tree
            .find_by_test_id("card-catch-up")
            .expect("catch-up rendered")
            .bounds;
        assert!(loading_frame
            .ui_tree
            .find_by_test_id("catch-up-skeleton")
            .is_some());
        assert!(loading_frame
            .ui_tree
            .find_by_test_id("catch-up-needs")
            .is_some());
        assert!(loading_frame
            .ui_tree
            .find_by_test_id("card-catch-up-btn")
            .is_some());

        state.features.cards.catch_up.entries.insert(
            task_id,
            CardCatchUpEntry {
                open: true,
                loading: false,
                since_ms: Some(since),
                updated_since: true,
                content: Some(ThreadCatchUp {
                    purpose: "Add a gift wrapping option to the fruit shop basket.".into(),
                    points: vec![
                        CatchUpPoint {
                            text: "Plan covers basket UI, pricing rules, and cart tests.".into(),
                        },
                        CatchUpPoint {
                            text: "Fee applies after any basket discount.".into(),
                        },
                        CatchUpPoint {
                            text: "Updated since your last look with gift note handling.".into(),
                        },
                    ],
                    generated_at: String::new(),
                    model: Some("claude".into()),
                    source: CatchUpSource::Model,
                }),
                requested_at_ms: None,
            },
        );
        let ready_frame = frame(&state);
        let ready_box = ready_frame
            .ui_tree
            .find_by_test_id("card-catch-up")
            .expect("catch-up rendered")
            .bounds;
        assert!(ready_frame
            .ui_tree
            .find_by_test_id("catch-up-purpose")
            .is_some());
        assert!(ready_frame
            .ui_tree
            .find_by_test_id("catch-up-updated")
            .is_some());
        assert!(ready_frame
            .ui_tree
            .find_by_test_id("catch-up-refresh")
            .is_some());
        assert!(
            (skel_box.height - ready_box.height).abs() <= 10.0,
            "skeleton height {} vs loaded height {}",
            skel_box.height,
            ready_box.height
        );
    }
}
