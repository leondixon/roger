pub mod code;
pub mod controls;
pub mod dnd;
pub mod editor;
pub mod focus;
pub mod interaction;
pub mod modal;
pub mod motion;
pub mod popover;
pub mod primitives;
pub mod rich;
pub mod rich_edit;
pub mod scroll;
mod selection;
pub mod surfaces;
pub mod table;
pub mod terminal;

pub use code::diff_view;
pub use controls::{
    autonomy_toggle, button, button_with_kbd, chip_toggle, deck_tab_pill, flat_radio_option, mode_toggle,
    focus_ringed, option_row, send_button, switch_sm, tab_pill, ButtonVariant,
};
pub use dnd::drag_preview;
pub use editor::{composer_spans, slack_text_field, text_field, FieldProps};
pub use rich_edit::InlineStyle;
pub use roger_text::slack_mrkdwn;
pub use interaction::{Clipboard, EditState, Host, Interaction, MemoryClipboard, Response};
pub use modal::{discard_bar, guard_close, modal};
pub use popover::{completions, menu, popover, preview_enter, tooltip_layer, MenuItem};
pub use primitives::{
    badge, divider, heading, hstack, kbd_chip, label, mono_line, paragraph, perf_metric_chip,
    spacer, status_dot, tone_colors, vstack, Tone,
};
pub use rich::markdown_view;
pub use selection::Selected;
pub use scroll::{
    pannable, quiet_scroll_area, quiet_virtual_list, scroll_area, scroll_axis, scroll_into_view,
    scroll_into_view_smooth, stick_to_end, virtual_list, virtual_list_around,
};
pub use surfaces::{card, orbit_banner, pill_surface, text_input};

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        AccentName, Color, FontWeight, IconKind, PaintCommand, Point, ResolvedTokens, Role, Size,
        ThemeMode, UiAction,
    };
    use roger_layout::{compute_frame, Element, LayoutStyle};
    use roger_text::select::SelectionMap;
    use roger_text::FontEngine;

    pub(crate) fn sample_tokens(theme: ThemeMode) -> ResolvedTokens {
        let dark = theme == ThemeMode::Dark;
        ResolvedTokens {
            theme,
            accent: AccentName::Indigo,
            generation: 1,
            bg_sidebar: Color::parse_css(if dark { "#08090a" } else { "#f4f5f7" }).unwrap(),
            bg_chat: Color::parse_css(if dark { "#101012" } else { "#ffffff" }).unwrap(),
            bg_surface: Color::parse_css(if dark { "#16171b" } else { "#eceef2" }).unwrap(),
            bg_surface_hover: Color::parse_css(if dark { "#1e2026" } else { "#e3e6ec" }).unwrap(),
            bg_surface_active: Color::parse_css(if dark { "#252730" } else { "#d9dde5" }).unwrap(),
            bg_track: Color::parse_css(if dark { "#16171b" } else { "#eceef2" }).unwrap(),
            bg_track_active: Color::parse_css(if dark { "#252730" } else { "#ffffff" }).unwrap(),
            bg_composer: Color::parse_css(if dark { "#1c1d22" } else { "#f2f3f6" }).unwrap(),
            bg_elevated: Color::parse_css(if dark { "#22242c" } else { "#ffffff" }).unwrap(),
            bg_selected: Color::parse_css(if dark {
                "rgba(255, 255, 255, 0.065)"
            } else {
                "rgba(0, 0, 0, 0.055)"
            })
            .unwrap(),
            sidebar_row_hover: Color::parse_css(if dark {
                "rgba(255, 255, 255, 0.045)"
            } else {
                "rgba(0, 0, 0, 0.045)"
            })
            .unwrap(),
            glass_pill_bg: Color::parse_css(if dark { "#16171b" } else { "#ffffff" }).unwrap(),
            border_subtle: Color::parse_css(if dark {
                "rgba(255, 255, 255, 0.068)"
            } else {
                "rgba(0, 0, 0, 0.075)"
            })
            .unwrap(),
            border_medium: Color::parse_css(if dark {
                "rgba(255, 255, 255, 0.12)"
            } else {
                "rgba(0, 0, 0, 0.13)"
            })
            .unwrap(),
            border_strong: Color::parse_css(if dark {
                "rgba(255, 255, 255, 0.20)"
            } else {
                "rgba(0, 0, 0, 0.22)"
            })
            .unwrap(),
            text_primary: Color::parse_css(if dark { "#eef0f2" } else { "#17181c" }).unwrap(),
            text_strong: Color::parse_css(if dark { "#f7f8f8" } else { "#08090a" }).unwrap(),
            text_secondary: Color::parse_css(if dark { "#9aa0a9" } else { "#4f535a" }).unwrap(),
            text_muted: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
            spark: Color::parse_css(if dark { "#d99b52" } else { "#9e651d" }).unwrap(),
            success: Color::parse_css(if dark { "#3fb950" } else { "#1a7330" }).unwrap(),
            warning: Color::parse_css(if dark { "#d4a72c" } else { "#8a5a00" }).unwrap(),
            danger: Color::parse_css(if dark { "#e5484d" } else { "#c4262b" }).unwrap(),
            danger_fill: Color::parse_css("#c4262b").unwrap(),
            danger_fill_hover: Color::parse_css("#a91f24").unwrap(),
            merged: Color::parse_css(if dark { "#a371f7" } else { "#8250df" }).unwrap(),
            ticket_triage: Color::parse_css(if dark { "#e3b341" } else { "#8a5a00" }).unwrap(),
            ticket_backlog: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
            ticket_todo: Color::parse_css(if dark { "#9aa0a9" } else { "#525760" }).unwrap(),
            ticket_in_progress: Color::parse_css(if dark { "#58a6ff" } else { "#0b5cad" }).unwrap(),
            ticket_in_review: Color::parse_css(if dark { "#b392f0" } else { "#6b3fc0" }).unwrap(),
            ticket_done: Color::parse_css(if dark { "#3fb950" } else { "#1a7330" }).unwrap(),
            ticket_cancelled: Color::parse_css(if dark { "#8b9099" } else { "#5f646c" }).unwrap(),
            accent_color: Color::parse_css("#5e6ad2").unwrap(),
            accent_hover: Color::parse_css(if dark { "#4f5bc4" } else { "#4e5bc4" }).unwrap(),
            accent_soft: Color::parse_css(if dark {
                "rgba(94, 106, 210, 0.16)"
            } else {
                "rgba(94, 106, 210, 0.12)"
            })
            .unwrap(),
            accent_border: Color::parse_css(if dark {
                "rgba(94, 106, 210, 0.36)"
            } else {
                "rgba(94, 106, 210, 0.32)"
            })
            .unwrap(),
            accent_text: Color::parse_css(if dark { "#8c95ee" } else { "#4652bd" }).unwrap(),
            text_on_accent: Color::WHITE,
            focus_ring: Color::parse_css(if dark { "#7b84e8" } else { "#5e6ad2" }).unwrap(),
            unread_dot: Color::parse_css("#5e6ad2").unwrap(),
            shadow_pop: Color::parse_css(if dark {
                "rgba(0, 0, 0, 0.38)"
            } else {
                "rgba(0, 0, 0, 0.14)"
            })
            .unwrap(),
            shadow_modal: Color::parse_css(if dark {
                "rgba(0, 0, 0, 0.40)"
            } else {
                "rgba(0, 0, 0, 0.18)"
            })
            .unwrap(),
            shadow_toast: Color::parse_css(if dark {
                "rgba(0, 0, 0, 0.35)"
            } else {
                "rgba(0, 0, 0, 0.14)"
            })
            .unwrap(),
            shadow_pill: Color::parse_css("rgba(0, 0, 0, 0.42)").unwrap(),
            size_2xs: 10.0,
            size_xs: 11.0,
            size_sm: 12.0,
            size_base: 13.0,
            size_ui: 13.5,
            size_md: 14.0,
            size_lg: 16.0,
            line_height: 1.45,
            radius_sm: 6.0,
            radius_md: 8.0,
            radius_lg: 12.0,
            radius_xl: 18.0,
            radius_pill: 24.0,
            row_h: 32.0,
            space_1: 4.0,
            space_2: 8.0,
            space_3: 12.0,
            space_4: 16.0,
            space_5: 20.0,
            space_6: 24.0,
        }
    }

    #[test]
    fn composes_full_card_and_composer_with_valid_layout_semantics_and_hits() {
        let tokens = sample_tokens(ThemeMode::Dark);
        let engine = FontEngine::new();

        let markdown = concat!(
            "# Architecture Decision\n",
            "\n",
            "Choose how Roger renders cards and diffs natively.\n",
            "\n",
            "- Crisp 1px borders across themes\n",
            "- Zero CSS parsing overhead\n",
            "\n",
            "> [!TIP]\n",
            "> Keep layout flat and high-contrast.\n",
            "\n",
            "```rust\n",
            "let card = roger_kit::card(\"decision\", &tokens);\n",
            "```\n",
            "\n",
            "---\n",
            "\n",
            "### Diff Preview\n",
        );

        let diff = concat!(
            "diff --git a/src/ui.rs b/src/ui.rs\n",
            "--- a/src/ui.rs\n",
            "+++ b/src/ui.rs\n",
            "@@ -10,3 +10,4 @@ fn render() {\n",
            " let mode = ThemeMode::Dark;\n",
            "-let border = 2.0;\n",
            "+let border = 1.0;\n",
            "+let crisp = true;\n",
        );

        let root = Element::column(Role::Window)
            .with_test_id("app-root")
            .with_label("Roger")
            .with_style(LayoutStyle::column().w(920.0).p(20.0).gap(16.0))
            .with_background(tokens.bg_chat)
            .child(orbit_banner("orbit-hero", 72.0, 1.25, 3, &tokens))
            .child(
                hstack(8.0)
                    .child(tab_pill(
                        "tab-all",
                        "All",
                        Some("4"),
                        true,
                        UiAction::SelectSidebarFilter(roger_core::TaskFilter::All),
                        false,
                        &tokens,
                    ))
                    .child(tab_pill(
                        "tab-action",
                        "Action",
                        Some("1"),
                        false,
                        UiAction::SelectSidebarFilter(roger_core::TaskFilter::NeedsAction),
                        true,
                        &tokens,
                    ))
                    .child(spacer())
                    .child(chip_toggle(
                        "toggle-auto",
                        "Autonomous",
                        true,
                        Some(IconKind::Bolt),
                        UiAction::ToggleAutonomous,
                        false,
                        &tokens,
                    )),
            )
            .child(
                card("decision-card", &tokens)
                    .child(
                        hstack(8.0)
                            .child(status_dot(Tone::Accent, 8.0, &tokens))
                            .child(label(
                                "ROGER-42",
                                tokens.size_sm,
                                FontWeight::SemiBold,
                                tokens.text_strong,
                            ))
                            .child(badge("Needs Decision", Tone::Warning, &tokens)),
                    )
                    .child(markdown_view(markdown, &tokens))
                    .child(diff_view(diff, &tokens))
                    .child(divider(&tokens))
                    .child(option_row(
                        "opt-native",
                        "Native GPU Widget Kit",
                        Some("Render flat high-contrast widgets via wgpu and taffy."),
                        true,
                        true,
                        UiAction::SelectDecisionOption {
                            decision_id: "d1".into(),
                            option_id: "native".into(),
                        },
                        false,
                        &tokens,
                    ))
                    .child(option_row(
                        "opt-fallback",
                        "Minimal Shell Only",
                        Some("Defer rich markdown and diff rendering."),
                        false,
                        false,
                        UiAction::SelectDecisionOption {
                            decision_id: "d1".into(),
                            option_id: "fallback".into(),
                        },
                        true,
                        &tokens,
                    ))
                    .child(
                        hstack(8.0)
                            .child(spacer())
                            .child(button(
                                "btn-revise",
                                "Revise",
                                ButtonVariant::Secondary,
                                None,
                                UiAction::ReviseDecision {
                                    decision_id: "d1".into(),
                                },
                                false,
                                false,
                                &tokens,
                            ))
                            .child(button(
                                "btn-approve",
                                "Approve",
                                ButtonVariant::Primary,
                                Some(IconKind::Check),
                                UiAction::ApproveDecision {
                                    decision_id: "d1".into(),
                                },
                                true,
                                true,
                                &tokens,
                            )),
                    ),
            )
            .child(
                pill_surface("composer-pill", true, &tokens).child(
                    hstack(8.0)
                        .child(
                            text_input(
                                "composer-input",
                                "Ship widget kit",
                                "Ask Roger anything...",
                                true,
                                &tokens,
                            )
                            .with_style(
                                LayoutStyle::row()
                                    .grow(1.0)
                                    .min_h(28.0)
                                    .px(4.0)
                                    .py(4.0)
                                    .gap(2.0)
                                    .align(roger_layout::Align::Center),
                            ),
                        )
                        .child(button(
                            "btn-send",
                            "Send",
                            ButtonVariant::Primary,
                            Some(IconKind::Send),
                            UiAction::SubmitComposer,
                            false,
                            false,
                            &tokens,
                        )),
                ),
            );

        let frame = compute_frame(&root, Size::new(920.0, 1400.0), &engine);

        for id in [
            "app-root",
            "orbit-hero",
            "tab-all",
            "tab-action",
            "toggle-auto",
            "decision-card",
            "opt-native",
            "opt-fallback",
            "btn-revise",
            "btn-approve",
            "composer-pill",
            "composer-input",
            "btn-send",
        ] {
            let node = frame
                .ui_tree
                .find_by_test_id(id)
                .unwrap_or_else(|| panic!("missing semantic node for {id}"));
            assert!(
                node.bounds.width > 0.0 && node.bounds.height > 0.0,
                "node {id} had zero bounds: {:?}",
                node.bounds
            );
        }

        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Heading && n.label == "Architecture Decision"));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Alert && n.label.contains("Tip")));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::CodeBlock && n.label == "rust"));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::CodeBlock && n.label == "diff"));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Separator));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Badge && n.label == "Recommended"));

        let toggle = frame.ui_tree.find_by_test_id("toggle-auto").unwrap();
        assert_eq!(toggle.role, Role::Switch);
        assert_eq!(toggle.checked, Some(true));

        let tab_all = frame.ui_tree.find_by_test_id("tab-all").unwrap();
        assert_eq!(tab_all.role, Role::Tab);
        assert!(tab_all.selected);

        let opt_native = frame.ui_tree.find_by_test_id("opt-native").unwrap();
        assert!(opt_native.selected);
        assert_eq!(opt_native.checked, Some(true));

        let composer = frame.ui_tree.find_by_test_id("composer-input").unwrap();
        assert_eq!(composer.role, Role::TextBox);
        assert!(composer.focused);
        assert_eq!(composer.value.as_deref(), Some("Ship widget kit"));

        let approve_node = frame.ui_tree.find_by_test_id("btn-approve").unwrap();
        assert_eq!(approve_node.role, Role::Button);
        assert!(approve_node.focused);
        let hit = frame
            .hit_test(approve_node.bounds.center())
            .expect("approve button should be hit-testable");
        assert_eq!(
            hit.action,
            Some(UiAction::ApproveDecision {
                decision_id: "d1".into()
            })
        );

        assert_eq!(
            frame.action_for_test_id("opt-fallback"),
            Some(&UiAction::SelectDecisionOption {
                decision_id: "d1".into(),
                option_id: "fallback".into()
            })
        );
        assert_eq!(
            frame.action_for_test_id("composer-input"),
            Some(&UiAction::FocusComposer)
        );
        assert_eq!(
            frame.action_for_test_id("btn-send"),
            Some(&UiAction::SubmitComposer)
        );

        assert!(frame
            .paint_list
            .commands
            .iter()
            .any(|cmd| matches!(cmd, PaintCommand::Orbit25 { active_workers: 3, .. })));
    }

    #[test]
    fn supports_light_theme_tones_and_empty_text_input_placeholder() {
        let tokens = sample_tokens(ThemeMode::Light);
        let engine = FontEngine::new();

        for tone in [
            Tone::Neutral,
            Tone::Accent,
            Tone::Success,
            Tone::Warning,
            Tone::Danger,
            Tone::Merged,
            Tone::Muted,
        ] {
            let (bg, border, fg) = tone_colors(tone, &tokens);
            assert!(bg.a > 0.0);
            assert!(border.a > 0.0);
            assert!(fg.a > 0.0);
        }

        let root = pill_surface("light-pill", false, &tokens)
            .child(text_input(
                "empty-input",
                "",
                "Type a command...",
                true,
                &tokens,
            ))
            .child(button(
                "danger-btn",
                "Delete",
                ButtonVariant::Danger,
                Some(IconKind::X),
                UiAction::NoOp,
                false,
                false,
                &tokens,
            ))
            .child(button(
                "ghost-btn",
                "Cancel",
                ButtonVariant::Ghost,
                None,
                UiAction::NoOp,
                true,
                false,
                &tokens,
            ));

        let frame = compute_frame(&root, Size::new(500.0, 300.0), &engine);
        let input = frame.ui_tree.find_by_test_id("empty-input").unwrap();
        assert_eq!(input.value.as_deref(), Some(""));
        assert!(input.focused);
        assert!(input.bounds.width > 0.0 && input.bounds.height >= 28.0);
    }

    #[test]
    fn renders_new_roger_primitives_with_exact_geometry_and_semantics() {
        let tokens = sample_tokens(ThemeMode::Dark);
        let engine = FontEngine::new();

        let root = Element::column(Role::Window)
            .with_test_id("kit-v2-root")
            .with_style(LayoutStyle::column().w(760.0).p(16.0).gap(12.0))
            .with_background(tokens.bg_chat)
            .child(
                hstack(8.0)
                    .child(deck_tab_pill(
                        "deck-plan",
                        "Plan",
                        tokens.success,
                        true,
                        UiAction::SelectDeckIndex(0),
                        false,
                        &tokens,
                    ))
                    .child(deck_tab_pill(
                        "deck-reply",
                        "Reply",
                        tokens.warning,
                        false,
                        UiAction::SelectDeckIndex(1),
                        true,
                        &tokens,
                    ))
                    .child(spacer())
                    .child(autonomy_toggle(
                        "auto-on",
                        true,
                        UiAction::ToggleAutonomous,
                        false,
                        &tokens,
                    ))
                    .child(autonomy_toggle(
                        "auto-off",
                        false,
                        UiAction::ToggleAutonomous,
                        false,
                        &tokens,
                    )),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(5.0))
                    .child(perf_metric_chip("CPU", "24%", Some(0.24), &tokens))
                    .child(perf_metric_chip("GPU", "68%", Some(0.68), &tokens))
                    .child(perf_metric_chip("RAM", "—", None, &tokens)),
            )
            .child(
                Element::column(Role::List)
                    .with_style(LayoutStyle::column().w_full())
                    .child(flat_radio_option(
                        "flat-opt-1",
                        "Direct native path",
                        Some("Render flat hairline rows without card borders."),
                        true,
                        true,
                        UiAction::SelectDecisionOption {
                            decision_id: "d2".into(),
                            option_id: "o1".into(),
                        },
                        false,
                        &tokens,
                    ))
                    .child(divider(&tokens))
                    .child(flat_radio_option(
                        "flat-opt-2",
                        "Keep legacy boxed rows",
                        Some("Use rounded border wrappers around each choice."),
                        false,
                        false,
                        UiAction::SelectDecisionOption {
                            decision_id: "d2".into(),
                            option_id: "o2".into(),
                        },
                        true,
                        &tokens,
                    )),
            )
            .child(
                hstack(8.0)
                    .child(switch_sm(true, &tokens).with_test_id("sw-on"))
                    .child(switch_sm(false, &tokens).with_test_id("sw-off"))
                    .child(kbd_chip("⌘1", true, &tokens).with_test_id("kbd-primary"))
                    .child(kbd_chip("⌘2", false, &tokens).with_test_id("kbd-secondary"))
                    .child(button_with_kbd(
                        "btn-kbd-primary",
                        "Approve",
                        ButtonVariant::Primary,
                        Some(IconKind::Check),
                        Some(IconKind::ChevronRight),
                        Some("⌘1"),
                        UiAction::ApproveDecision {
                            decision_id: "d2".into(),
                        },
                        false,
                        false,
                        &tokens,
                    ))
                    .child(button_with_kbd(
                        "btn-kbd-secondary",
                        "Dismiss",
                        ButtonVariant::Secondary,
                        None,
                        None,
                        Some("⌘2"),
                        UiAction::DismissDeckCard("d2".into()),
                        true,
                        true,
                        &tokens,
                    ))
                    .child(send_button(
                        "send-primary",
                        true,
                        false,
                        30.0,
                        UiAction::SubmitComposer,
                        false,
                        &tokens,
                    ))
                    .child(send_button(
                        "send-amber",
                        true,
                        true,
                        28.0,
                        UiAction::SubmitComposer,
                        true,
                        &tokens,
                    ))
                    .child(send_button(
                        "send-disabled",
                        false,
                        false,
                        30.0,
                        UiAction::SubmitComposer,
                        false,
                        &tokens,
                    )),
            );

        let frame = compute_frame(&root, Size::new(760.0, 600.0), &engine);

        let sw_on = frame.ui_tree.find_by_test_id("sw-on").unwrap();
        assert_eq!((sw_on.bounds.width, sw_on.bounds.height), (26.0, 16.0));
        let sw_on_thumb = frame.ui_tree.get(sw_on.children[0]).unwrap();
        assert_eq!(sw_on_thumb.bounds.x - sw_on.bounds.x, 13.0);
        assert_eq!(sw_on_thumb.bounds.y - sw_on.bounds.y, 3.0);
        assert_eq!(
            (sw_on_thumb.bounds.width, sw_on_thumb.bounds.height),
            (10.0, 10.0)
        );

        let sw_off = frame.ui_tree.find_by_test_id("sw-off").unwrap();
        let sw_off_thumb = frame.ui_tree.get(sw_off.children[0]).unwrap();
        assert_eq!(sw_off_thumb.bounds.x - sw_off.bounds.x, 3.0);
        assert_eq!(sw_off_thumb.bounds.y - sw_off.bounds.y, 3.0);

        let auto_on = frame.ui_tree.find_by_test_id("auto-on").unwrap();
        assert_eq!(auto_on.role, Role::Switch);
        assert_eq!(auto_on.checked, Some(true));
        assert!(auto_on.bounds.width > 0.0 && auto_on.bounds.height >= 22.0);

        let auto_off = frame.ui_tree.find_by_test_id("auto-off").unwrap();
        assert_eq!(auto_off.role, Role::Switch);
        assert_eq!(auto_off.checked, Some(false));

        let deck_plan = frame.ui_tree.find_by_test_id("deck-plan").unwrap();
        assert_eq!(deck_plan.role, Role::Tab);
        assert!(deck_plan.selected);
        assert_eq!(deck_plan.bounds.height, 24.0);

        let deck_reply = frame.ui_tree.find_by_test_id("deck-reply").unwrap();
        assert_eq!(deck_reply.role, Role::Tab);
        assert!(!deck_reply.selected);
        assert_eq!(deck_reply.bounds.height, 24.0);

        let btn_primary = frame.ui_tree.find_by_test_id("btn-kbd-primary").unwrap();
        assert_eq!(btn_primary.role, Role::Button);
        assert_eq!(btn_primary.bounds.height, 26.0);
        assert!(btn_primary.bounds.width > 60.0);

        let btn_secondary = frame.ui_tree.find_by_test_id("btn-kbd-secondary").unwrap();
        assert_eq!(btn_secondary.role, Role::Button);
        assert!(btn_secondary.focused);
        assert_eq!(btn_secondary.bounds.height, 26.0);

        let send_primary = frame.ui_tree.find_by_test_id("send-primary").unwrap();
        assert_eq!(
            (send_primary.bounds.width, send_primary.bounds.height),
            (30.0, 30.0)
        );
        assert!(!send_primary.disabled);
        assert_eq!(
            frame
                .hit_test(send_primary.bounds.center())
                .and_then(|h| h.action.as_ref()),
            Some(&UiAction::SubmitComposer)
        );

        let send_amber = frame.ui_tree.find_by_test_id("send-amber").unwrap();
        assert_eq!(
            (send_amber.bounds.width, send_amber.bounds.height),
            (28.0, 28.0)
        );

        let send_disabled = frame.ui_tree.find_by_test_id("send-disabled").unwrap();
        assert!(send_disabled.disabled);
        assert_eq!(
            frame
                .hit_test(send_disabled.bounds.center())
                .and_then(|h| h.action.as_ref()),
            None
        );

        let flat_1 = frame.ui_tree.find_by_test_id("flat-opt-1").unwrap();
        assert!(flat_1.selected);
        assert_eq!(flat_1.checked, Some(true));
        assert!((flat_1.bounds.width - 728.0).abs() < 1.0);
        assert!(!frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Badge && n.label == "Recommended"));
        assert!(frame
            .ui_tree
            .nodes
            .iter()
            .any(|n| n.role == Role::Text && n.label == "Recommended"));

        let cpu = frame.ui_tree.find_by_label("CPU 24%").unwrap();
        let gpu = frame.ui_tree.find_by_label("GPU 68%").unwrap();
        let ram = frame.ui_tree.find_by_label("RAM —").unwrap();
        assert!(cpu.bounds.width > 100.0 && gpu.bounds.width > 100.0 && ram.bounds.width > 100.0);
        let total_perf_w = cpu.bounds.width + gpu.bounds.width + ram.bounds.width + 10.0;
        assert!(
            (total_perf_w - 728.0).abs() < 1.5,
            "expected perf row to fill 728px, got {total_perf_w}"
        );
        assert!(cpu.bounds.height > 20.0);
        let gpu_track = frame.ui_tree.get(gpu.children[1]).unwrap();
        assert_eq!(gpu_track.bounds.height, 3.0);
        assert_eq!(gpu_track.children.len(), 1);
        let gpu_fill = frame.ui_tree.get(gpu_track.children[0]).unwrap();
        let expected_fill = gpu_track.bounds.width * 0.68;
        assert!(
            (gpu_fill.bounds.width - expected_fill).abs() < 1.5,
            "expected fill ~{expected_fill}, got {:?}",
            gpu_fill.bounds
        );
        let ram_track = frame.ui_tree.get(ram.children[1]).unwrap();
        assert_eq!(ram_track.bounds.height, 3.0);
        assert!(ram_track.children.is_empty());

        let kbd_p = frame.ui_tree.find_by_test_id("kbd-primary").unwrap();
        let kbd_s = frame.ui_tree.find_by_test_id("kbd-secondary").unwrap();
        assert!(kbd_p.bounds.width > 0.0 && kbd_p.bounds.height > 0.0);
        assert!(kbd_s.bounds.width > 0.0 && kbd_s.bounds.height > 0.0);
    }

    fn md_frame(text: &str, state: &rich::MdViewState) -> roger_core::FrameOutput {
        let tokens = sample_tokens(ThemeMode::Dark);
        let events = |event: rich::MdEvent| Some(UiAction::Custom(format!("{event:?}")));
        let view = rich::MarkdownView {
            events: Some(&events),
            state: Some(state),
            ..rich::MarkdownView::new("doc")
        };
        let root = Element::column(Role::Window)
            .with_style(LayoutStyle::column().w(600.0))
            .child(view.view(text, &tokens));
        compute_frame(&root, Size::new(600.0, 4000.0), &FontEngine::new())
    }

    fn actions(frame: &roger_core::FrameOutput) -> Vec<String> {
        frame
            .hit_regions
            .iter()
            .filter_map(|h| match &h.action {
                Some(UiAction::Custom(s)) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn markdown_links_and_images_carry_events() {
        let md = "[a](https://x.com) [b](src/a.rs#L2-L4) [c](#top) [d](roger-action:go:now) ![i](https://x.com/i.png)";
        let got = actions(&md_frame(md, &rich::MdViewState::default()));
        for expected in [
            "OpenUrl(\"https://x.com\")",
            "OpenFile { path: \"src/a.rs\", line_start: Some(2), line_end: Some(4) }",
            "ShowAnchor(\"top\")",
            "RunAction { name: \"go\", arg: \"now\" }",
            "OpenImage { src: \"https://x.com/i.png\", alt: \"i\" }",
        ] {
            assert!(got.iter().any(|a| a == expected), "{expected} not in {got:?}");
        }
    }

    #[test]
    fn long_code_collapses_until_its_block_is_toggled() {
        let code: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        let md = format!("```txt\n{code}```");
        let mut state = rich::MdViewState::default();
        let has = |frame: &roger_core::FrameOutput, label: &str| {
            frame.ui_tree.nodes.iter().any(|n| n.label == label)
        };
        let collapsed = md_frame(&md, &state);
        assert!(has(&collapsed, "Show all 40 lines"));
        assert!(state.apply(&rich::MdEvent::ToggleBlock("doc/0".into())));
        let open = md_frame(&md, &state);
        assert!(has(&open, "Show less"));
        let height = |f: &roger_core::FrameOutput| {
            f.ui_tree.find_by_test_id("doc/0/content").unwrap().bounds.height
        };
        assert!((height(&open) - height(&collapsed) - 16.0 * (14.0 * 1.62)).abs() < 0.01);
    }

    #[test]
    fn carousels_switch_slides_and_wide_code_scrolls_within_bounds() {
        let mut state = rich::MdViewState::default();
        let md = format!(
            "````carousel\nfirst\n<!-- slide -->\nsecond\n````\n\n```\n{}\n```",
            "wide ".repeat(60)
        );
        let painted = |f: &roger_core::FrameOutput, text: &str| {
            f.paint_list.commands.iter().any(|c| {
                matches!(c, PaintCommand::RichText { text: t, .. } if t.plain_text() == text)
            })
        };
        let frame = md_frame(&md, &state);
        assert!(painted(&frame, "first") && !painted(&frame, "second"));
        state.apply(&rich::MdEvent::ShowSlide {
            block: "doc/0".into(),
            index: 1,
        });
        state.scroll_x("doc/1", 1e6, &frame.ui_tree);
        let frame = md_frame(&md, &state);
        assert!(painted(&frame, "second") && !painted(&frame, "first"));
        let bounds = |id: &str| frame.ui_tree.find_by_test_id(id).unwrap().bounds;
        let (view, content) = (bounds("doc/1/view"), bounds("doc/1/content"));
        assert!((content.x + content.width - view.x - view.width).abs() < 0.5);
    }

    fn selection_map(frame: &roger_core::FrameOutput) -> SelectionMap {
        SelectionMap::new(&frame.paint_list, &FontEngine::new(), "doc")
    }

    #[test]
    fn copying_a_whole_document_returns_its_markdown() {
        let md = "## Title\n\nSome **bold**, _italic_, ~~gone~~ and `code` with a [link](https://x.com/a).\n\n\
                  - one\n- two\n  - nested\n- [x] done\n\n3. third\n4. fourth\n\n\
                  > quoted\n> lines\n>\n> again\n\n\
                  > [!TIP]\n> Use it\n\n\
                  ```rust\nlet a = \"x\"; // note\n\nlet b = 1;\n```\n\n\
                  | A | B |\n| --- | --: |\n| 1 | **2** |\n| 3 | 4 |\n\nend";
        let frame = md_frame(md, &rich::MdViewState::default());
        let map = selection_map(&frame);
        let all = map.all().unwrap();
        assert_eq!(map.markdown(&all), md);
        let plain = map.plain_text(&all);
        assert!(plain.starts_with("Title\n\nSome bold, italic, gone and code with a link.\n\none\ntwo\nnested"));
        assert!(plain.ends_with("A\tB\n1\t2\n3\t4\n\nend"), "{plain}");
    }

    #[test]
    fn dragging_selects_between_blocks_in_either_direction() {
        let frame = md_frame("alpha beta\n\n- gamma delta", &rich::MdViewState::default());
        let map = selection_map(&frame);
        let block = |i: usize| {
            let mut found = frame.paint_list.commands.iter().filter_map(|c| match c {
                PaintCommand::RichText { bounds, .. } => Some(*bounds),
                _ => None,
            });
            found.nth(i).unwrap()
        };
        let beta = map.word_at(&map.hit(Point::new(block(0).x + 50.0, block(0).y + 8.0)).unwrap());
        let beta = beta.unwrap();
        assert_eq!(map.plain_text(&beta), "beta");
        assert_eq!(map.markdown(&beta), "beta");

        let end = map.hit(Point::new(5000.0, 5000.0)).unwrap();
        let down = roger_text::select::TextSelection {
            anchor: beta.anchor.clone(),
            focus: end.clone(),
        };
        let up = roger_text::select::TextSelection {
            anchor: end,
            focus: beta.anchor,
        };
        assert_eq!(map.markdown(&down), "beta\n\n- gamma delta");
        assert_eq!(map.markdown(&up), map.markdown(&down));
        let rects = map.rects(&down);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[1].x, block(1).x);
        assert!(map.is_over_text(rects[0].center()) && !map.is_over_text(Point::new(590.0, 8.0)));

        let mut paint = frame.paint_list.clone();
        map.highlight(&down, Color::WHITE).insert_into(&mut paint);
        assert_eq!(paint.commands.len(), frame.paint_list.commands.len() + 2);
        let quad = paint.commands.iter().position(|c| matches!(c, PaintCommand::Rect { bounds, .. } if *bounds == rects[0]));
        assert!(matches!(paint.commands[quad.unwrap() + 1], PaintCommand::RichText { .. }));
    }

    #[test]
    fn selection_ignores_text_outside_its_clip_and_scope() {
        let mut state = rich::MdViewState::default();
        let md = format!("```\n{}\n```", "wide ".repeat(60));
        let frame = md_frame(&md, &state);
        state.scroll_x("doc/0", 300.0, &frame.ui_tree);
        let frame = md_frame(&md, &state);
        let map = selection_map(&frame);
        let view = frame.ui_tree.find_by_test_id("doc/0/view").unwrap().bounds;
        for rect in map.rects(&map.all().unwrap()) {
            assert!(rect.x >= view.x && rect.right() <= view.right());
        }
        let other = SelectionMap::new(&frame.paint_list, &FontEngine::new(), "elsewhere");
        assert!(other.all().is_none() && other.hit(view.center()).is_none());
    }

    #[test]
    fn positions_inside_right_to_left_and_empty_lines_are_in_order() {
        let frame = md_frame("שלום עולם\n\n```\na\n\nb\n```", &rich::MdViewState::default());
        let map = selection_map(&frame);
        let line = map.rects(&map.block_at(&map.hit(Point::new(0.0, 0.0)).unwrap()).unwrap())[0];
        let left = map.hit(Point::new(line.x + 1.0, line.y + 5.0)).unwrap();
        let right = map.hit(Point::new(line.right() - 1.0, line.y + 5.0)).unwrap();
        assert!(right.offset == 0 && left.offset == "שלום עולם".len(), "{left:?} {right:?}");
        let code = map.all().unwrap().focus;
        let rects = map.rects(&map.block_at(&code).unwrap());
        assert_eq!(rects.len(), 3);
        assert_eq!(map.hit(Point::new(400.0, rects[1].center().y)).unwrap().offset, 2);
    }
}
