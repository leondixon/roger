use crate::features::widgets::{banner, loading, small_button};
use crate::main_view::RenderCtx;
use roger_core::{Role, TerminalAction};
use roger_kit::{ButtonVariant, Tone};
use roger_layout::{Dim, Element, LayoutStyle};
use roger_protocol::RunCommand;
use roger_state::features::terminal::terminal_screen_id;

pub fn view(ctx: &RenderCtx<'_>, terminal_id: &str) -> Element {
    let state = ctx.state;
    let mut column = Element::column(Role::Region)
        .with_test_id(format!("terminal:{terminal_id}"))
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip());

    let Some(session) = state.features.terminal.sessions.get(terminal_id) else {
        return column.child(loading(ctx, "terminal-loading", "Loading terminal…"));
    };

    if !state.connection.is_live() && !state.connection.is_demo() {
        column = column.child(banner(
            ctx,
            "terminal-offline",
            Tone::Warning,
            "Not connected to Roger",
            "Typing and new output resume when the connection is back.",
            Vec::new(),
        ));
    }
    if !session.loaded {
        let command = RunCommand::TerminalBuffer {
            id: terminal_id.to_string(),
        };
        if let Some(error) = state.load_error(command) {
            column = column.child(banner(
                ctx,
                "terminal-error",
                Tone::Danger,
                "Couldn’t load the terminal",
                error,
                vec![small_button(
                    ctx,
                    "terminal-retry",
                    "Try again",
                    ButtonVariant::Secondary,
                    None,
                    TerminalAction::Reload(terminal_id.to_string()).into(),
                )],
            ));
        }
    }

    let screen_id = terminal_screen_id(terminal_id);
    let focused = ctx.is_focused(&screen_id);
    let mut screen = match &session.screen {
        Some(screen) => (**screen).clone(),
        // why: the window sizes the terminal from this element before there is a screen to show.
        None => Element::container(Role::TextBox).with_label("Interactive terminal"),
    };
    screen.role = Role::TextBox;
    screen.style = screen.style.grow(1.0).min_h(0.0).w_full();
    screen.style.height = Dim::Auto;
    column.child(
        screen
            .with_test_id(screen_id)
            .with_focusable(true)
            .with_focused(focused),
    )
}
