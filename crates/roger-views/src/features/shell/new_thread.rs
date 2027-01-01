use super::compact::TAP;
use crate::features::composer::launcher;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, Edges, FontWeight, IconKind, Role, ShellAction, SubmitKey, UiAction,
};
use roger_kit::{label, paragraph, scroll_area, scroll_into_view, spacer, text_field, FieldProps};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::composer::LAUNCHER_DRAFT;

const FIELD: &str = "launcher-input";

fn header_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    text: &str,
    ink: roger_core::Color,
    action: UiAction,
) -> Element {
    let _ = ctx;
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .min_w(72.0)
                .h(TAP)
                .px(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(text, 15.0, FontWeight::Medium, ink))
}

fn header(ctx: &RenderCtx<'_>, can_start: bool, has_goal: bool) -> Element {
    let tokens = ctx.tokens;
    let start_ink = if can_start && has_goal {
        tokens.accent_text
    } else {
        tokens.text_muted
    };
    let start = header_button(
        ctx,
        "new-thread-start",
        "Start",
        start_ink,
        UiAction::SubmitComposer,
    )
    .with_disabled(!(can_start && has_goal));
    Element::row(Role::Region)
        .with_test_id("new-thread-header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(TAP + 4.0)
                .px(10.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(header_button(
            ctx,
            "new-thread-cancel",
            "Cancel",
            tokens.text_secondary,
            ShellAction::CloseNewThread.into(),
        ))
        .child(spacer())
        .child(label(
            "New thread",
            16.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(spacer())
        .child(start)
}

fn section_label(ctx: &RenderCtx<'_>, text: &str) -> Element {
    label(text, 11.0, FontWeight::SemiBold, ctx.tokens.text_muted)
        .with_style(LayoutStyle::default().margin(Edges::new(4.0, 0.0, 0.0, 4.0)))
}

fn goal_field(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let focused = ctx.is_focused(FIELD);
    let editor = text_field(
        ctx.ui,
        FIELD,
        FieldProps {
            value: Some(ctx.state.composer_text.as_str()),
            placeholder: "What should this thread do?",
            size: 16.0,
            lines: 5..=12,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(UiAction::SubmitComposer),
            catch_all: ctx.state.active_input == roger_core::TextInputTarget::Launcher,
            spellcheck: true,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_style(LayoutStyle::default().w_full());
    Element::column(Role::Region)
        .with_test_id("launcher-pill")
        .with_label("Thread goal")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .min_h(140.0)
                .p(12.0)
                .shrink(0.0),
        )
        .with_action(UiAction::Ui(roger_core::UiCommand::Focus {
            id: FIELD.to_string(),
        }))
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(tokens.radius_lg)
        .child(editor)
}

fn row(
    ctx: &RenderCtx<'_>,
    id: &str,
    title: &str,
    value: Element,
    chevron: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let value_wrap = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .min_w(0.0)
                .shrink(1.0)
                .align(Align::Center)
                .justify(Justify::End)
                .clip(),
        )
        .child(value);
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(title)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .min_h(TAP + 4.0)
                .px(14.0)
                .gap(10.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_lg)
        .child(
            label(title, 15.0, FontWeight::Medium, tokens.text_primary)
                .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(spacer())
        .child(value_wrap)
        .children(chevron.then(|| Element::icon(IconKind::ChevronRight, tokens.text_muted, 16.0)))
}

fn offline_notice(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let text = "Can't reach the hub. Your text is saved here and Start works again once you're back online.";
    Element::row(Role::Alert)
        .with_test_id("new-thread-offline")
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .p(10.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.danger))
        .with_radius(tokens.radius_md)
        .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 14.0))
        .child(paragraph(text, 12.5, tokens.text_primary, 1.4))
}

fn start_button(ctx: &RenderCtx<'_>, can_start: bool, has_goal: bool) -> Element {
    let tokens = ctx.tokens;
    let ready = can_start && has_goal;
    let text = if can_start {
        "Start thread"
    } else {
        "Start when online"
    };
    Element::row(Role::Button)
        .with_test_id("new-thread-start-button")
        .with_label(text)
        .with_action(UiAction::SubmitComposer)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_disabled(!ready)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(TAP + 4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if ready {
            tokens.accent_color
        } else {
            tokens.bg_surface_active
        })
        .with_radius(tokens.radius_lg)
        .child(label(
            text,
            15.0,
            FontWeight::SemiBold,
            if ready {
                tokens.text_on_accent
            } else {
                tokens.text_muted
            },
        ))
}

fn project_value(ctx: &RenderCtx<'_>) -> Element {
    launcher::repo_chip(ctx)
}

pub(crate) fn sheet(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let can_start = state.can_start_new_thread();
    let has_goal = !state.composer_text.trim().is_empty()
        || state
            .features
            .composer
            .extras
            .get(LAUNCHER_DRAFT)
            .is_some_and(|extras| *extras != Default::default());
    let options_open = state.features.shell.new_thread_options_open;

    let mut body = scroll_area(ctx.ui, "new-thread-body", tokens)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .p(12.0)
                .gap(10.0)
                .clip(),
        )
        .child(goal_field(ctx));
    if !can_start {
        body = body.child(offline_notice(ctx));
    }
    if let Some(notice) = launcher::hub_away_notice(ctx) {
        body = body.child(notice);
    }
    body = body.child(section_label(ctx, "PROJECT")).child(row(
        ctx,
        "new-thread-project",
        "Project",
        project_value(ctx),
        true,
        UiAction::ToggleRepoPopover,
    ));
    if state.repo_popover_open {
        body = body.child(launcher::repo_menu(ctx));
    }
    body = body
        .child(section_label(ctx, "ROUTING"))
        .child(
            Element::row(Role::Region)
                .with_test_id("new-thread-routing")
                .with_label("Routing")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_h(TAP)
                        .px(14.0)
                        .gap(10.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_lg)
                .child(label("Auto", 15.0, FontWeight::Medium, tokens.text_primary))
                .child(spacer())
                .child(label(
                    "Roger picks the model",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )),
        )
        .child(row(
            ctx,
            "new-thread-more-options",
            "More options",
            Element::icon(
                if options_open {
                    IconKind::ChevronUp
                } else {
                    IconKind::ChevronDown
                },
                tokens.text_muted,
                14.0,
            ),
            false,
            ShellAction::ToggleNewThreadOptions.into(),
        ));
    if options_open {
        let mut chips = Element::row(Role::Region)
            .with_test_id("new-thread-options")
            .with_label("New thread options")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .wrapping()
                    .shrink(0.0),
            )
            .child(launcher::autonomous_group(ctx))
            .child(launcher::loop_chip(ctx))
            .child(launcher::preset_chip(ctx));
        if state.can_choose_machine() {
            chips = chips.child(launcher::node_chip(ctx));
        }
        body = scroll_into_view(body.child(chips), "new-thread-options");
    }
    body = body
        .children(launcher::option_popovers(ctx));
    let footer = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 10.0))
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(start_button(ctx, can_start, has_goal));

    Element::column(Role::Region)
        .with_test_id("new-thread-sheet")
        .with_label("New thread")
        .with_style(LayoutStyle::column().w_full().grow(1.0).min_h(0.0).clip())
        .with_background(tokens.bg_chat)
        .child(header(ctx, can_start, has_goal))
        .child(body)
        .child(footer)
}

#[cfg(test)]
mod tests {
    use crate::render_view_with;
    use roger_core::{AccentName, ShellAction, Size, ThemeMode, UiAction, ViewMode};
    use roger_kit::Interaction;
    use roger_state::{AppState, ConnectionStatus};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    fn tree_has(state: &AppState, id: &str) -> bool {
        let tokens = TokenBundle::embedded().resolve(ThemeMode::Dark, AccentName::Indigo, 1);
        let engine = FontEngine::new();
        let ui = Interaction::default();
        let frame = render_view_with(
            state,
            &tokens,
            Size::new(393.0, 852.0),
            ViewMode::Main,
            0.0,
            &ui,
            0,
            &engine,
        );
        frame.ui_tree.find_by_test_id(id).is_some()
    }

    #[test]
    fn the_phone_top_bar_opens_a_sheet_that_replaces_the_tab_bar_and_inline_box() {
        let mut state = AppState::demo();
        assert!(tree_has(&state, "compact-new-thread"));
        assert!(tree_has(&state, "compact-tab-bar"));
        assert!(!tree_has(&state, "launcher-input"));

        state.apply_action(ShellAction::OpenNewThread.into());
        assert!(tree_has(&state, "new-thread-sheet"));
        assert!(tree_has(&state, "launcher-input"));
        assert!(!tree_has(&state, "compact-tab-bar"));
        assert!(!tree_has(&state, "new-thread-offline"));
    }

    #[test]
    fn the_sheet_says_so_when_the_hub_is_unreachable() {
        let mut state = AppState::demo();
        state.connection = ConnectionStatus::Offline("hub unreachable".into());
        state.apply_action(ShellAction::OpenNewThread.into());
        state.apply_action(UiAction::ComposerInput("Add a share button".into()));
        assert!(tree_has(&state, "new-thread-offline"));
    }
}
