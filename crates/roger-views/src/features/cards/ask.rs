use crate::main_view::RenderCtx;
use roger_core::{Edges, FontWeight, Role};
use roger_kit::label;
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::logic::threads::subthreads::short_subthread_names;
use roger_state::DeckCard;

pub fn under_parent(ctx: &RenderCtx<'_>, card: &DeckCard, shown: Element) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let Some(ask) = &card.ask else {
        return shown;
    };
    let Some(parent) = state.task_by_id(&ask.parent_id) else {
        return shown;
    };
    let subs: Vec<_> = state
        .tasks
        .iter()
        .filter(|task| task.parent_task_id.as_deref() == Some(parent.id.as_str()))
        .collect();
    let names = short_subthread_names(&subs);
    let Some(name) = subs
        .iter()
        .zip(names)
        .find_map(|(task, name)| (task.id == card.task_id).then_some(name))
    else {
        return shown;
    };
    let waiting = ask.waiting.len();
    let position = if waiting > 1 {
        format!(" · 1 of {waiting}")
    } else {
        String::new()
    };
    let asks = format!("{name} needs you{position}");

    let header = Element::row(Role::Region)
        .with_test_id("ask-from")
        .with_label(format!("{}: {asks}", parent.title))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(2.0)
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().shrink(1.0).min_w(0.0).clip())
                .child(
                    label(
                        parent.title.as_str(),
                        11.0,
                        FontWeight::SemiBold,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                ),
        )
        .child(label(asks, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis());
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .min_h(0.0)
                .shrink(1.0)
                .gap(6.0),
        )
        .child(header)
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .min_h(0.0)
                        .shrink(1.0)
                        .padding(Edges {
                            left: 18.0,
                            right: 0.0,
                            top: 0.0,
                            bottom: 0.0,
                        }),
                )
                .child(shown),
        )
}
