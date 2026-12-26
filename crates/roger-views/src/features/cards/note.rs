use crate::main_view::RenderCtx;
use roger_core::{CardsAction, Role, SubmitKey, UiAction};
use roger_kit::{send_button, text_field, FieldProps};
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::fields::note_field;

pub(crate) fn note_dock(
    ctx: &RenderCtx<'_>,
    name: &str,
    decision_id: &str,
    placeholder: &str,
) -> Element {
    let tokens = ctx.tokens;
    let field = note_field(decision_id);
    let note = ctx.state.decision_note(decision_id);
    let submit: UiAction = CardsAction::SubmitNote.into();
    let send = format!("{name}-send");
    let editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(note),
            placeholder,
            size: 12.0,
            lines: 1..=5,
            submit_key: if ctx.state.send_with_cmd_enter {
                SubmitKey::CmdEnter
            } else {
                SubmitKey::Enter
            },
            on_submit: Some(submit.clone()),
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label(placeholder);
    Element::row(Role::Region)
        .with_test_id(format!("{name}-dock"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(22.0)
                .py(10.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(editor),
        )
        .child(send_button(
            &send,
            !note.trim().is_empty(),
            false,
            26.0,
            submit,
            ctx.is_hovered(&send),
            tokens,
        ))
}
