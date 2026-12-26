use crate::features::composer::{composer, Composer};
use crate::main_view::RenderCtx;
use roger_core::{CardsAction, Role};
use roger_layout::{Element, LayoutStyle};
use roger_state::features::cards::decision_draft_key;
use roger_state::fields::note_field;

pub(super) fn docked(ctx: &RenderCtx<'_>, test_id: String, props: &Composer<'_>) -> Element {
    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_style(LayoutStyle::column().w_full().px(22.0).py(10.0).shrink(0.0))
        .child(composer(ctx, props))
}

pub(crate) fn note_dock(
    ctx: &RenderCtx<'_>,
    name: &str,
    decision_id: &str,
    placeholder: &str,
) -> Element {
    let field = note_field(decision_id);
    let draft = decision_draft_key(decision_id);
    let props = Composer {
        field: &field,
        draft: &draft,
        value: ctx.state.decision_note(decision_id),
        placeholder,
        lines: 1..=5,
        submit: CardsAction::SubmitNote.into(),
        send_label: "Send note",
        stop: None,
        catch_all: false,
    };
    docked(ctx, format!("{name}-dock"), &props)
}
