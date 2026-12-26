use super::shell::{self, CardButton};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, CardsAction, CursorKind, Edges, FontWeight, HoldAction, IconKind, Role,
    UiAction, UiCommand,
};
use roger_kit::{label, paragraph, popover, text_field, ButtonVariant, FieldProps};
use roger_layout::{Align, Element, LayoutStyle, Placement, Side};
use roger_protocol::{OrchTask, TaskCommand};
use roger_state::features::cards::hold::{HOLD_ADD, HOLD_PICKER, HOLD_SEARCH};
use roger_state::logic::integrations::hold_request::HoldOffer;
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::DeckCard;

fn action(hold: HoldAction) -> UiAction {
    CardsAction::Hold(hold).into()
}

fn busy(ctx: &RenderCtx<'_>, task_id: &str) -> bool {
    ctx.state.is_loading(TaskCommand::Block {
        task_id: task_id.to_string(),
        body: Default::default(),
    })
}
pub fn hold_buttons(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    send_as_note: UiAction,
) -> Option<Vec<Element>> {
    ctx.state.hold_offer(card)?;
    let busy = busy(ctx, &card.task_id);
    Some(vec![
        CardButton::new("hold-send-note", "Send as a note", send_as_note)
            .enabled(!busy)
            .build(ctx)
            .with_tooltip("Send this to the agent instead of holding the card"),
        CardButton::new(
            "hold-card",
            "Hold card",
            action(HoldAction::Hold(card.id.clone())),
        )
        .variant(ButtonVariant::Primary)
        .kbd("⌘1")
        .enabled(!busy)
        .build(ctx),
    ])
}

pub fn hold_bar(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let offer = ctx.state.hold_offer(card)?;
    let tokens = ctx.tokens;
    let busy = busy(ctx, &card.task_id);
    let title = match offer.picks.len() {
        0 => "Hold this card? Pick the threads to wait for.",
        1 => "Hold this card until this thread is done?",
        _ => "Hold this card until these threads are done?",
    };

    let mut items: Vec<Element> = offer
        .picks
        .iter()
        .map(|thread| chip(ctx, card, thread, busy))
        .collect();
    items.push(
        CardButton::new(
            HOLD_ADD,
            "Add thread",
            UiAction::Ui(UiCommand::TogglePopover {
                id: HOLD_PICKER.to_string(),
                anchor: AnchorTo::Node(HOLD_ADD.to_string()),
            }),
        )
        .variant(ButtonVariant::Ghost)
        .icon(IconKind::Plus)
        .enabled(!busy)
        .build(ctx),
    );
    let mut chips = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    while !items.is_empty() {
        let rest = items.split_off(items.len().min(3));
        chips = chips.child(shell::row().children(items));
        items = rest;
    }

    Some(
        Element::column(Role::Region)
            .with_test_id("hold-bar")
            .with_label(title)
            .on_escape(action(HoldAction::Dismiss(card.id.clone())))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(22.0, 10.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border))
            .child(label(
                title,
                12.0,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(chips)
            .children(picker(ctx, card, &offer)),
    )
}

fn chip(ctx: &RenderCtx<'_>, card: &DeckCard, thread: &OrchTask, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let id = format!("hold-remove-{}", thread.id);
    let remove = Element::row(Role::Button)
        .with_test_id(id.clone())
        .with_label(format!("Don’t wait for {}", thread.title))
        .with_action(action(HoldAction::Toggle {
            card_id: card.id.clone(),
            thread_id: thread.id.clone(),
        }))
        .with_disabled(busy)
        .with_focusable(!busy)
        .with_cursor(CursorKind::Pointer)
        .with_style(LayoutStyle::row().p(2.0).shrink(0.0))
        .with_radius(3.0)
        .with_background(if ctx.is_hovered(&id) || ctx.is_focused(&id) {
            tokens.bg_surface_hover
        } else {
            tokens.bg_elevated
        })
        .child(Element::icon(IconKind::X, tokens.text_muted, 11.0));
    Element::row(Role::Region)
        .with_tooltip(thread.title.clone())
        .with_style(
            LayoutStyle::row()
                .align(Align::Center)
                .gap(4.0)
                .px(8.0)
                .py(2.0)
                .max_w(260.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_radius(tokens.radius_sm)
        .child(label(
            thread.title.as_str(),
            11.0,
            FontWeight::Regular,
            tokens.text_primary,
        ))
        .child(remove)
}

fn picker(ctx: &RenderCtx<'_>, card: &DeckCard, offer: &HoldOffer<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    popover(
        ctx.ui,
        HOLD_PICKER,
        Placement {
            side: Side::Top,
            ..Default::default()
        },
        tokens,
        || {
            let query = ctx.state.field_text(HOLD_SEARCH).to_lowercase();
            let matches: Vec<&&OrchTask> = offer
                .candidates
                .iter()
                .filter(|thread| {
                    let title = thread.title.to_lowercase();
                    query.split_whitespace().all(|word| title.contains(word))
                })
                .collect();
            let search = text_field(
                ctx.ui,
                HOLD_SEARCH,
                FieldProps {
                    value: Some(ctx.state.field_text(HOLD_SEARCH)),
                    placeholder: "Search threads",
                    size: tokens.size_sm,
                    ..Default::default()
                },
                tokens,
            )
            .with_label("Search threads");
            let mut list = roger_kit::scroll_area(ctx.ui, "hold-list", tokens)
                .with_role(Role::List)
                .with_label("Threads to wait for")
                .with_style(LayoutStyle::column().w_full().max_h(220.0).clip());
            if matches.is_empty() {
                let empty = if offer.candidates.is_empty() {
                    "No other open threads."
                } else {
                    "No threads match."
                };
                list = list.child(paragraph(empty, 11.0, tokens.text_muted, 1.4));
            }
            for thread in matches {
                let picked = offer.picks.iter().any(|pick| pick.id == thread.id);
                list = list.child(row(ctx, card, thread, picked));
            }
            Element::column(Role::Dialog)
                .with_label("Threads to wait for")
                .with_style(LayoutStyle::column().w(300.0).p(8.0).gap(6.0))
                .child(
                    Element::column(Role::Region)
                        .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
                        .with_background(tokens.bg_composer)
                        .with_border(Border::new(1.0, tokens.border_medium))
                        .with_radius(tokens.radius_sm)
                        .child(search),
                )
                .child(list)
        },
    )
}

fn row(ctx: &RenderCtx<'_>, card: &DeckCard, thread: &OrchTask, picked: bool) -> Element {
    let tokens = ctx.tokens;
    let id = format!("hold-pick-{}", thread.id);
    let active = ctx.is_hovered(&id) || ctx.is_focused(&id);
    let mut row = Element::row(Role::Switch)
        .with_test_id(id)
        .with_label(thread.title.clone())
        .with_checked(Some(picked))
        .with_action(action(HoldAction::Toggle {
            card_id: card.id.clone(),
            thread_id: thread.id.clone(),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(6.0)
                .py(4.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm);
    if active {
        row = row.with_background(tokens.bg_surface_hover);
    }
    let tick = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w(14.0).h(14.0).shrink(0.0))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(3.0);
    row.child(if picked {
        tick.child(Element::icon(IconKind::Check, tokens.accent_text, 11.0))
    } else {
        tick
    })
    .child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().grow(1.0).min_w(0.0).clip())
            .child(label(
                thread.title.as_str(),
                11.0,
                FontWeight::Regular,
                tokens.text_primary,
            )),
    )
    .child(label(
        describe_thread_status(thread).label,
        10.0,
        FontWeight::Regular,
        tokens.text_muted,
    ))
}
