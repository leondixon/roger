use roger_core::{
    ArtifactViewMode, Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    InspectorTab, ResolvedTokens, Role, Shadow, TextAlign, TextInputTarget, TextStyle, ThemeMode,
    UiAction,
};
use roger_kit::{
    autonomy_toggle, badge, divider, hstack, label, mono_line, paragraph, send_button, spacer,
    status_dot, vstack, Tone,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask, OrchTaskStatus};
use roger_state::AppState;
use roger_text::{parse_markdown, parse_unified_diff, AlertKind, DiffLine, DiffLineKind, MdBlock};

const SAMPLE_DIFF: &str = concat!(
    "diff --git a/src/sprites.js b/src/sprites.js\n",
    "--- a/src/sprites.js\n",
    "+++ a/src/sprites.js\n",
    "@@ -12,6 +12,11 @@ export function renderSprite(fruit) {\n",
    "   const img = document.createElement(\"img\");\n",
    "   img.src = fruit.spriteUrl;\n",
    "-  img.alt = \"\";\n",
    "+  img.alt = describeFruitSprite(fruit);\n",
    "+  img.setAttribute(\"role\", \"img\");\n",
    "   return img;\n",
    " }\n",
);

const FRUIT1_CART_DIFF: &str = concat!(
    "@@ -1,5 +1,6 @@\n",
    " export const DELIVERY_PENCE = 295;\n",
    " export const FREE_DELIVERY_FROM = 1500;\n",
    "+export const DISCOUNT_CODES = { PIXEL10: 10, FRUITY25: 25 };\n",
    " \n",
    " export function setQuantity(cart, fruit, quantity) {\n",
    "   const allowed = Math.min(Math.max(quantity, 0), fruit.stock);\n",
    "@@ -19,12 +20,19 @@ export function count(cart) {\n",
    "   return Object.values(cart).reduce((sum, quantity) => sum + quantity, 0);\n",
    " }\n",
    " \n",
    "-export function totals(cart, fruits) {\n",
    "+export function discountFor(code, subtotal) {\n",
    "+  const percent = DISCOUNT_CODES[code.trim().toUpperCase()] ?? 0;\n",
    "+  return Math.round((subtotal * percent) / 100);\n",
    "+}\n",
    "+\n",
    "+export function totals(cart, fruits, code = '') {\n",
    "   const subtotal = Object.entries(cart).reduce(\n",
    "     (sum, [id, quantity]) => sum + fruits.find((fruit) => fruit.id === id).price * quantity,\n",
    "     0,\n",
    "   );\n",
    "-  const free = subtotal === 0 || subtotal >= FREE_DELIVERY_FROM;\n",
    "+  const discount = discountFor(code, subtotal);\n",
    "+  const spend = subtotal - discount;\n",
    "+  const free = subtotal === 0 || spend >= FREE_DELIVERY_FROM;\n",
    "   const delivery = free ? 0 : DELIVERY_PENCE;\n",
    "-  return { subtotal, delivery, total: subtotal + delivery };\n",
    "+  return { subtotal, discount, delivery, total: spend + delivery };\n",
    " }\n",
);

const FRUIT1_TEST_DIFF: &str = concat!(
    "@@ -1,6 +1,6 @@\n",
    " import { test } from 'node:test';\n",
    " import assert from 'node:assert/strict';\n",
    "-import { totals } from '../src/cart.js';\n",
    "+import { discountFor, totals } from '../src/cart.js';\n",
    " \n",
    " test('applies PIXEL10 and FRUITY25 ignoring case and spaces', () => {\n",
    "+  assert.equal(discountFor(' pixel10 ', 2000), 200);\n",
    "+  assert.equal(discountFor('fruity25', 2000), 500);\n",
    "+  const result = totals({ apples: 4 }, [{ id: 'apples', price: 400 }], 'PIXEL10');\n",
    "+  assert.equal(result.discount, 160);\n",
    "+  assert.equal(result.delivery, 295);\n",
    " });\n",
);

const GIFT_WRAPPING_DOC: &str = concat!(
    "# Gift wrapping\n\n",
    "## Basket\n\n",
    "A \"Wrap it as a gift\" tick box above the totals.\n\n",
    "## Price\n\n",
    "`totals` in `src/cart.js` adds the fee after any discount.\n\n",
    "## Checks\n\n",
    "A test for wrapped and unwrapped baskets.\n",
);

pub fn build_inspector_view(
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let task = state
        .inspector_task_id
        .as_deref()
        .and_then(|id| state.task_by_id(id))
        .or_else(|| state.tasks.first());

    let dialog_label = task
        .map(|t| format!("Thread inspector: {}", t.title))
        .unwrap_or_else(|| "Thread inspector".to_string());

    let mut root = Element::column(Role::Dialog)
        .with_test_id("thread-inspector")
        .with_label(dialog_label)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::fill())
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .with_action(UiAction::NoOp)
        .child(build_header_bar(
            state,
            task,
            tokens,
            hovered_test_id,
            focused_test_id,
        ))
        .child(divider(tokens));

    if let Some(relations_bar) = build_relations_bar(state, task, tokens, hovered_test_id) {
        root = root.child(relations_bar).child(divider(tokens));
    }

    if state.inspector_tab == InspectorTab::Artifacts {
        root = root.child(build_artifacts_tab(
            state,
            task,
            tokens,
            hovered_test_id,
            focused_test_id,
        ));
    } else {
        root = root
            .child(build_center_body(
                state,
                task,
                tokens,
                hovered_test_id,
                focused_test_id,
            ))
            .child(build_followup_bar(
                state,
                task,
                tokens,
                hovered_test_id,
                focused_test_id,
            ));
    }

    if state.inspector_switcher_open {
        root = root.child(build_switcher_menu(state, task, tokens, hovered_test_id));
    }

    if state.action_in_repo_menu_open {
        if let Some(t) = task.filter(|t| state.can_action_in_repo(t)) {
            root = root.child(crate::overlays::build_action_in_repo_popover(
                state,
                &t.id,
                tokens,
                hovered_test_id,
                AbsoluteInset {
                    left: None,
                    right: Some(14.0),
                    top: Some(50.0),
                    bottom: None,
                },
                Justify::End,
            ));
        }
    }

    root
}

fn build_header_bar(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let raw_title = task
        .map(|t| t.title.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_demo {
            "Describe each fruit sprite for screen readers"
        } else {
            "Thread"
        });
    let display_title = truncate_chars(raw_title, 34);

    let ticket_key = task
        .map(task_ticket_key)
        .unwrap_or_else(|| if is_demo { "PFS-5" } else { "ROGER" }.to_string());

    let artifact_count = task
        .map(|t| {
            let count = state.artifacts_for_task(&t.id).len();
            if is_demo { count.max(1) } else { count }
        })
        .unwrap_or(if is_demo { 1 } else { 0 });

    let switcher_hovered = hovered_test_id == Some("inspector-thread-switcher");
    let switcher_focused = focused_test_id == Some("inspector-thread-switcher");
    let switcher_bg = if state.inspector_switcher_open {
        tokens.bg_surface_active
    } else if switcher_hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };

    let mut title_btn = Element::row(Role::Button)
        .with_test_id("inspector-thread-switcher")
        .with_label(format!("Switch thread: {raw_title}"))
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(7.0)
                .align(Align::Center)
                .gap(6.0)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleInspectorSwitcher)
        .with_focusable(true)
        .with_focused(switcher_focused)
        .with_selected(state.inspector_switcher_open)
        .with_cursor(CursorKind::Pointer)
        .child(label(
            display_title,
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(Element::icon(
            IconKind::ChevronDown,
            tokens.text_muted,
            10.0,
        ));

    if switcher_bg.a > 0.0 {
        title_btn = title_btn.with_background(switcher_bg);
    }
    if switcher_focused {
        title_btn = title_btn.with_border(Border::new(1.5, tokens.focus_ring));
    } else if state.inspector_switcher_open || switcher_hovered {
        title_btn = title_btn.with_border(Border::new(1.0, tokens.border_subtle));
    }

    let ticket_badge = Element::row(Role::Badge)
        .with_label(ticket_key.clone())
        .with_style(
            LayoutStyle::row()
                .px(7.0)
                .py(2.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(label(
            ticket_key,
            11.0,
            FontWeight::SemiBold,
            tokens.accent_text,
        ));

    let hairline = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h(16.0).shrink(0.0))
        .with_background(tokens.border_subtle);

    let artifacts_label = format!("All artifacts ({artifact_count})");

    let is_repoless = task.is_some_and(OrchTask::is_repoless);
    let mut tab_list = Element::row(Role::TabList)
        .with_label("Inspector tabs")
        .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
        .child(inspector_tab_pill(
            "inspector-tab-artifacts",
            InspectorTab::Artifacts,
            &artifacts_label,
            IconKind::Layers,
            state.inspector_tab == InspectorTab::Artifacts,
            hovered_test_id == Some("inspector-tab-artifacts"),
            focused_test_id == Some("inspector-tab-artifacts"),
            tokens,
        ))
        .child(inspector_tab_pill(
            "inspector-tab-activity",
            InspectorTab::Activity,
            InspectorTab::Activity.label(),
            IconKind::Activity,
            state.inspector_tab == InspectorTab::Activity,
            hovered_test_id == Some("inspector-tab-activity"),
            focused_test_id == Some("inspector-tab-activity"),
            tokens,
        ));

    if !is_repoless {
        tab_list = tab_list
            .child(inspector_tab_pill(
                "inspector-tab-diff",
                InspectorTab::Diff,
                InspectorTab::Diff.label(),
                IconKind::GitCompare,
                state.inspector_tab == InspectorTab::Diff,
                hovered_test_id == Some("inspector-tab-diff"),
                focused_test_id == Some("inspector-tab-diff"),
                tokens,
            ))
            .child(inspector_tab_pill(
                "inspector-tab-impact",
                InspectorTab::Impact,
                InspectorTab::Impact.label(),
                IconKind::Share,
                state.inspector_tab == InspectorTab::Impact,
                hovered_test_id == Some("inspector-tab-impact"),
                focused_test_id == Some("inspector-tab-impact"),
                tokens,
            ))
            .child(inspector_tab_pill(
                "inspector-tab-guide",
                InspectorTab::ReviewGuide,
                if state.inspector_tab == InspectorTab::Artifacts {
                    "Review"
                } else {
                    InspectorTab::ReviewGuide.label()
                },
                IconKind::ListChecks,
                state.inspector_tab == InspectorTab::ReviewGuide,
                hovered_test_id == Some("inspector-tab-guide"),
                focused_test_id == Some("inspector-tab-guide"),
                tokens,
            ));
    }

    let close_hovered = hovered_test_id == Some("inspector-close");
    let close_focused = focused_test_id == Some("inspector-close");
    let close_border = if close_focused {
        Border::new(1.5, tokens.focus_ring)
    } else if close_hovered {
        Border::new(1.0, tokens.border_medium)
    } else {
        Border::new(1.0, tokens.border_subtle)
    };
    let close_bg = if close_hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface.with_alpha(0.55)
    };

    let close_btn = Element::row(Role::Button)
        .with_test_id("inspector-close")
        .with_label("Close inspector")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(close_bg)
        .with_border(close_border)
        .with_radius(6.0)
        .with_action(UiAction::CloseInspector)
        .with_focusable(true)
        .with_focused(close_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::text(
            "Esc",
            TextStyle {
                font: FontKind::Mono,
                size: 10.5,
                weight: FontWeight::Medium,
                line_height: 1.2,
                color: tokens.text_muted,
                align: TextAlign::Center,
                wrap: false,
            },
        ))
        .child(Element::icon(IconKind::X, tokens.text_secondary, 12.0));

    let mut right_controls = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0));

    let refresh_hovered = hovered_test_id == Some("inspector-refresh");
    let refresh_focused = focused_test_id == Some("inspector-refresh");
    let mut refresh_btn = Element::row(Role::Button)
        .with_test_id("inspector-refresh")
        .with_label("Refresh thread")
        .with_style(
            LayoutStyle::row()
                .w(26.0)
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_action(UiAction::ShowToast("Thread synced".to_string()))
        .with_focusable(true)
        .with_focused(refresh_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Refresh,
            if refresh_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            12.0,
        ));
    if refresh_hovered {
        refresh_btn = refresh_btn.with_background(tokens.bg_surface_hover);
    }
    if refresh_focused {
        refresh_btn = refresh_btn.with_border(Border::new(1.5, tokens.focus_ring));
    }

    match state.inspector_tab {
        InspectorTab::Artifacts => {
            let version_hovered = hovered_test_id == Some("inspector-artifact-version");
            let version_focused = focused_test_id == Some("inspector-artifact-version");
            let version_pill = Element::row(Role::Button)
                .with_test_id("inspector-artifact-version")
                .with_label("v1 Agent")
                .with_style(
                    LayoutStyle::row()
                        .h(26.0)
                        .px(8.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if version_hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_border(if version_focused {
                    Border::new(1.5, tokens.focus_ring)
                } else {
                    Border::new(1.0, tokens.border_subtle)
                })
                .with_radius(6.0)
                .with_action(UiAction::ShowToast("Viewing version v1".to_string()))
                .with_focusable(true)
                .with_focused(version_focused)
                .with_cursor(CursorKind::Pointer)
                .child(status_dot(Tone::Accent, 6.0, tokens))
                .child(label("v1", 10.5, FontWeight::SemiBold, tokens.text_strong))
                .child(label(
                    "Agent",
                    10.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(Element::icon(
                    IconKind::ChevronDown,
                    tokens.text_muted,
                    9.5,
                ));

            let side_chat_hovered = hovered_test_id == Some("inspector-side-chat");
            let side_chat_focused = focused_test_id == Some("inspector-side-chat");
            let side_chat_btn = Element::row(Role::Button)
                .with_test_id("inspector-side-chat")
                .with_label("Side chat")
                .with_style(
                    LayoutStyle::row()
                        .h(26.0)
                        .px(8.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if side_chat_hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface.with_alpha(0.65)
                })
                .with_border(if side_chat_focused {
                    Border::new(1.5, tokens.focus_ring)
                } else {
                    Border::new(1.0, tokens.border_subtle)
                })
                .with_radius(6.0)
                .with_action(UiAction::ShowToast("Side chat ready".to_string()))
                .with_focusable(true)
                .with_focused(side_chat_focused)
                .with_cursor(CursorKind::Pointer)
                .child(Element::icon(
                    IconKind::MessageSquare,
                    tokens.text_muted,
                    11.0,
                ))
                .child(label(
                    "Side chat",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ));

            let save_hovered = hovered_test_id == Some("inspector-artifact-save");
            let save_focused = focused_test_id == Some("inspector-artifact-save");
            let save_btn = Element::row(Role::Button)
                .with_test_id("inspector-artifact-save")
                .with_label("Save artifact")
                .with_style(
                    LayoutStyle::row()
                        .h(26.0)
                        .px(8.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if save_hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_border(if save_focused {
                    Border::new(1.5, tokens.focus_ring)
                } else {
                    Border::new(1.0, tokens.border_subtle)
                })
                .with_radius(6.0)
                .with_action(UiAction::ShowToast("Artifact saved".to_string()))
                .with_focusable(true)
                .with_focused(save_focused)
                .with_cursor(CursorKind::Pointer)
                .child(Element::icon(IconKind::Check, tokens.text_secondary, 11.0))
                .child(label(
                    "Save",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                ));

            right_controls = right_controls
                .child(version_pill)
                .child(side_chat_btn)
                .child(save_btn);
        }
        InspectorTab::Diff | InspectorTab::Impact if !is_repoless => {
            let live_diff = task
                .and_then(|t| state.task_diffs.get(&t.id))
                .filter(|d| d.available);
            let branch = live_diff
                .and_then(|d| d.branch.as_deref())
                .filter(|b| !b.is_empty())
                .or_else(|| task.and_then(|t| t.branch.as_deref()).filter(|b| !b.is_empty()))
                .unwrap_or(if is_demo {
                    "roger/discount-codes"
                } else {
                    "main"
                });
            let short_branch = truncate_chars(branch, 18);
            let file_count = if let Some(diff) = live_diff {
                diff.files.len()
            } else if is_demo && task.is_some_and(|t| t.id == "otask_fruit_1") {
                2usize
            } else {
                task.map(|t| {
                    let count = state
                        .artifacts_for_task(&t.id)
                        .into_iter()
                        .filter(|a| a.kind == "diff")
                        .count();
                    if is_demo { count.max(1) } else { count }
                })
                .unwrap_or(if is_demo { 1 } else { 0 })
            };
            let files_label = if file_count == 1 {
                "1 file changed".to_string()
            } else {
                format!("{file_count} files changed")
            };
            let files_pill = Element::row(Role::Badge)
                .with_label(files_label.clone())
                .with_style(
                    LayoutStyle::row()
                        .h(20.0)
                        .px(6.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(5.0)
                .child(label(
                    files_label,
                    10.5,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ));
            let branch_info = Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 11.0))
                .child(Element::text(
                    short_branch,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Regular,
                        line_height: 1.2,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(label("·", 10.5, FontWeight::Regular, tokens.text_muted))
                .child(files_pill);
            right_controls = right_controls.child(branch_info).child(refresh_btn);
        }
        InspectorTab::Activity | InspectorTab::ReviewGuide | InspectorTab::Diff | InspectorTab::Impact => {
            let (status_label, status_tone) = task
                .map(task_badge_for)
                .unwrap_or(("Building", Tone::Accent));
            right_controls = right_controls
                .child(status_pill_badge(status_label, status_tone, tokens))
                .child(refresh_btn);
        }
    }

    if task.is_some_and(|t| state.can_action_in_repo(t)) {
        let action_hovered = hovered_test_id == Some("inspector-action-in-repo-btn");
        let action_focused = focused_test_id == Some("inspector-action-in-repo-btn");
        let action_btn = Element::row(Role::Button)
            .with_test_id("inspector-action-in-repo-btn")
            .with_label("Action in repo…")
            .with_style(
                LayoutStyle::row()
                    .h(26.0)
                    .px(8.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if state.action_in_repo_menu_open {
                tokens.accent_soft
            } else if action_hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(if action_focused {
                Border::new(1.5, tokens.focus_ring)
            } else if state.action_in_repo_menu_open {
                Border::new(1.0, tokens.accent_border)
            } else {
                Border::new(1.0, tokens.border_subtle)
            })
            .with_radius(6.0)
            .with_action(UiAction::ToggleActionInRepoMenu)
            .with_focusable(true)
            .with_focused(action_focused)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Folder, tokens.text_secondary, 11.0))
            .child(label(
                "Action in repo…",
                11.0,
                FontWeight::Medium,
                tokens.text_primary,
            ));
        right_controls = right_controls.child(action_btn);
    }

    right_controls = right_controls
        .child(autonomy_toggle(
            "inspector-autonomy",
            state.autonomous_mode,
            UiAction::ToggleAutonomous,
            hovered_test_id == Some("inspector-autonomy"),
            tokens,
        ))
        .child(close_btn);

    let mut header = Element::row(Role::Region)
        .with_test_id("inspector-header")
        .with_label("Inspector header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .padding(Edges::new(0.0, 14.0, 0.0, 88.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(title_btn)
        .child(ticket_badge);

    if let Some(t) = task {
        for source_id in &t.source_task_ids {
            let source_ref = state.format_source_thread_ref(source_id);
            let tid = format!("inspector-source-chip-{source_id}");
            let hovered = hovered_test_id == Some(tid.as_str());
            header = header.child(
                Element::row(Role::Button)
                    .with_test_id(tid)
                    .with_label(format!("From {source_ref}"))
                    .with_action(UiAction::OpenInspector {
                        task_id: source_id.clone(),
                        tab: InspectorTab::Activity,
                    })
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .px(6.0)
                            .py(1.5)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if hovered {
                        tokens.bg_surface_hover
                    } else {
                        tokens.bg_surface
                    })
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(4.0)
                    .child(Element::text(
                        format!("From {source_ref}"),
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.0,
                            weight: FontWeight::Medium,
                            line_height: 1.2,
                            color: tokens.text_muted,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )),
            );
        }
    }

    header
        .child(hairline)
        .child(tab_list)
        .child(spacer())
        .child(right_controls)
}

fn build_switcher_menu(
    state: &AppState,
    active_task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Element {
    let active_id = active_task.map(|t| t.id.as_str());

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .align(Align::Center),
        )
        .child(label(
            "SWITCH THREAD",
            10.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(label(
            format!("{} threads", state.tasks.len()),
            10.5,
            FontWeight::Medium,
            tokens.text_muted,
        ));

    let mut list = Element::column(Role::List)
        .with_label("Threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::all(6.0))
                .gap(2.0),
        );

    for t in &state.tasks {
        let item_id = format!("inspector-switcher-item-{}", t.id);
        let is_selected = active_id == Some(t.id.as_str());
        let is_hovered = hovered_test_id == Some(item_id.as_str());
        let (_, tone) = task_badge_for(t);
        let key = task_ticket_key(t);

        let bg = if is_selected {
            tokens.accent_soft
        } else if is_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        };

        let mut row = Element::row(Role::ListItem)
            .with_test_id(item_id)
            .with_label(format!("{key} {}", t.title))
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(9.0)
                    .py(7.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_radius(7.0)
            .with_action(UiAction::OpenInspector {
                task_id: t.id.clone(),
                tab: state.inspector_tab,
            })
            .with_focusable(true)
            .with_selected(is_selected)
            .with_cursor(CursorKind::Pointer)
            .child(status_dot(tone, 6.0, tokens))
            .child(Element::text(
                key,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::SemiBold,
                    line_height: 1.25,
                    color: if is_selected {
                        tokens.accent_text
                    } else {
                        tokens.text_muted
                    },
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(
                label(
                    truncate_chars(&t.title, 28),
                    11.5,
                    if is_selected {
                        FontWeight::SemiBold
                    } else {
                        FontWeight::Medium
                    },
                    if is_selected {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                )
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            );

        if is_selected {
            row = row
                .with_border(Border::new(1.0, tokens.accent_border))
                .child(Element::icon(IconKind::Check, tokens.accent_text, 11.0));
        }
        if bg.a > 0.0 {
            row = row.with_background(bg);
        }

        list = list.child(row);
    }

    Element::column(Role::Region)
        .with_test_id("inspector-switcher-menu")
        .with_label("Thread switcher menu")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tl(46.0, 88.0))
                .w(320.0)
                .max_h(440.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(10.0)
        .with_action(UiAction::NoOp)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 12.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
        .child(header)
        .child(divider(tokens))
        .child(list)
}

fn build_relations_bar(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
) -> Option<Element> {
    let task = task?;
    let is_demo = state.connection.is_demo();
    let (relation_prefix, target_task_id, target_key, target_status, status_color) =
        if is_demo && task.id == "otask_fruit_1" {
            (
                "Blocks",
                "otask_fruit_2".to_string(),
                "FRUIT-2".to_string(),
                "In review".to_string(),
                tokens.merged,
            )
        } else if is_demo && task.id == "otask_fruit_2" {
            (
                "Blocked by",
                "otask_fruit_1".to_string(),
                "FRUIT-1".to_string(),
                "In review".to_string(),
                tokens.merged,
            )
        } else if let Some(blocker) = task.blocked_by.first() {
            let target = state.task_by_id(&blocker.task_id);
            let key = target
                .map(task_ticket_key)
                .unwrap_or_else(|| {
                    if !blocker.title.is_empty() {
                        blocker.title.clone()
                    } else {
                        blocker.task_id.clone()
                    }
                });
            let (st_label, st_tone) = target
                .map(task_badge_for)
                .unwrap_or(("Blocked", Tone::Warning));
            (
                "Blocked by",
                blocker.task_id.clone(),
                key,
                st_label.to_string(),
                st_tone.dot_color(tokens),
            )
        } else {
            let parent_id = task.parent_task_id.as_deref().filter(|s| !s.is_empty())?;
            let target = state.task_by_id(parent_id);
            let key = target
                .map(task_ticket_key)
                .unwrap_or_else(|| parent_id.to_string());
            let (st_label, st_tone) = target
                .map(task_badge_for)
                .unwrap_or(("Parent", Tone::Accent));
            (
                "Subthread of",
                parent_id.to_string(),
                key,
                st_label.to_string(),
                st_tone.dot_color(tokens),
            )
        };

    let pill_hovered = hovered_test_id == Some("inspector-relation-pill");
    let pill_bg = if pill_hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let status_icon = if target_status == "In review" {
        IconKind::TicketInReview
    } else if target_status == "Blocked" || target_status == "Paused" {
        IconKind::TicketBacklog
    } else {
        IconKind::TicketTodo
    };

    let pill = Element::row(Role::Button)
        .with_test_id("inspector-relation-pill")
        .with_label(format!("{relation_prefix} {target_key} {target_status}"))
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(pill_bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .with_action(UiAction::OpenInspector {
            task_id: target_task_id,
            tab: state.inspector_tab,
        })
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(status_icon, status_color, 12.0))
        .child(label(
            target_key,
            11.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(label(
            target_status,
            11.0,
            FontWeight::Medium,
            status_color,
        ));

    Some(
        Element::row(Role::Region)
            .with_test_id("inspector-relations-bar")
            .with_label("Thread relations")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(28.0)
                    .px(16.0)
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_sidebar)
            .child(label(
                relation_prefix,
                11.0,
                FontWeight::Medium,
                tokens.text_muted,
            ))
            .child(pill),
    )
}

#[allow(clippy::too_many_arguments)]
fn inspector_tab_pill(
    test_id: &str,
    tab: InspectorTab,
    text: &str,
    icon: IconKind,
    active: bool,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let (bg, border, fg) = if active {
        (
            tokens.accent_soft,
            Some(Border::new(1.0, tokens.accent_border)),
            tokens.accent_text,
        )
    } else if hovered {
        (tokens.bg_surface_hover, None, tokens.text_primary)
    } else {
        (Color::TRANSPARENT, None, tokens.text_secondary)
    };

    let final_border = if focused {
        Some(Border::new(1.5, tokens.focus_ring))
    } else {
        border
    };

    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_action(UiAction::SelectInspectorTab(tab))
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 11.5))
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    if let Some(b) = final_border {
        el = el.with_border(b);
    }
    el
}

fn build_artifacts_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let task_artifacts: Vec<&OrchArtifact> = task
        .map(|t| state.artifacts_for_task(&t.id))
        .unwrap_or_default();

    struct ArtifactDisplay {
        title: String,
        kind_badge: String,
        is_decision: bool,
        is_diff: bool,
        age: String,
        content: String,
    }

    let entries: Vec<ArtifactDisplay> = if !task_artifacts.is_empty() {
        task_artifacts
            .iter()
            .map(|a| {
                let title = if a.id == "oart_spec_fruit_5" {
                    "Gift wrapping plan".to_string()
                } else if !a.title.is_empty() {
                    a.title.clone()
                } else {
                    "Artifact".to_string()
                };
                let kind_badge = match a.kind.as_str() {
                    "spec" => "Spec",
                    "doc" => "Doc",
                    "diff" => "Diff",
                    _ => "Artifact",
                }
                .to_string();
                let content = if a.id == "oart_spec_fruit_5" {
                    GIFT_WRAPPING_DOC.to_string()
                } else {
                    a.content
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("# {title}\n\nNo content recorded yet."))
                };
                let is_diff = a.kind == "diff" || content.trim_start().starts_with("diff --git");
                ArtifactDisplay {
                    title,
                    kind_badge,
                    is_decision: a.decision_id.is_some() || a.kind == "spec",
                    is_diff,
                    age: "11h ago".to_string(),
                    content,
                }
            })
            .collect()
    } else {
        let fallback_title = task
            .map(|t| t.title.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Gift wrapping plan".to_string());
        let fallback_body = task
            .map(|t| {
                format!(
                    "# {}\n\n## Summary\n\n{}\n\n## Goal\n\n{}\n",
                    t.title,
                    if t.latest_summary.trim().is_empty() {
                        "In progress."
                    } else {
                        t.latest_summary.trim()
                    },
                    if t.goal.trim().is_empty() {
                        "Complete the assigned task."
                    } else {
                        t.goal.trim()
                    }
                )
            })
            .unwrap_or_else(|| GIFT_WRAPPING_DOC.to_string());
        vec![ArtifactDisplay {
            title: fallback_title,
            kind_badge: "Spec".to_string(),
            is_decision: true,
            is_diff: false,
            age: "11h ago".to_string(),
            content: fallback_body,
        }]
    };

    let count_pill = Element::row(Role::Badge)
        .with_label(entries.len().to_string())
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .py(1.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(label(
            entries.len().to_string(),
            10.5,
            FontWeight::SemiBold,
            tokens.text_secondary,
        ));

    let sidebar_header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(40.0)
                .px(14.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            "All artifacts",
            12.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(count_pill)
        .child(spacer())
        .child(Element::icon(IconKind::Layers, tokens.text_muted, 13.0));

    let mut card_list = Element::column(Role::List)
        .with_label("Artifacts list")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(Edges::all(10.0))
                .gap(8.0),
        );

    for (idx, entry) in entries.iter().enumerate() {
        let active = idx == 0;
        let card_bg = if active {
            tokens.accent_soft
        } else {
            tokens.bg_surface.with_alpha(0.55)
        };
        let card_border = if active {
            Border::new(1.0, tokens.accent_border)
        } else {
            Border::new(1.0, tokens.border_subtle)
        };

        let mut tags_row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(5.0))
            .child(mini_pill(
                &entry.kind_badge,
                tokens.bg_surface_active,
                tokens.text_secondary,
            ))
            .child(mini_pill(
                "Latest",
                tokens.bg_surface_active,
                tokens.text_secondary,
            ));

        if entry.is_decision {
            tags_row = tags_row.child(mini_pill(
                "Decision",
                tokens.warning.with_alpha(0.18),
                tokens.warning,
            ));
        }

        tags_row = tags_row.child(spacer()).child(label(
            &entry.age,
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));

        let card = Element::column(Role::ListItem)
            .with_label(entry.title.clone())
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::all(10.0))
                    .gap(8.0),
            )
            .with_background(card_bg)
            .with_border(card_border)
            .with_radius(8.0)
            .with_selected(active)
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(7.0))
                    .child(Element::icon(
                        if entry.is_diff {
                            IconKind::GitCompare
                        } else {
                            IconKind::FileText
                        },
                        tokens.accent_text,
                        12.0,
                    ))
                    .child(label(
                        truncate_chars(&entry.title, 24),
                        12.0,
                        FontWeight::SemiBold,
                        tokens.text_strong,
                    )),
            )
            .child(tags_row);

        card_list = card_list.child(card);
    }

    let left_sidebar = Element::column(Role::Region)
        .with_test_id("inspector-artifacts-sidebar")
        .with_label("All artifacts sidebar")
        .with_style(
            LayoutStyle::column()
                .w(240.0)
                .h_full()
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .child(sidebar_header)
        .child(divider(tokens))
        .child(card_list);

    let v_divider = Element::container(Role::Separator)
        .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
        .with_background(tokens.border_subtle);

    let segmented = Element::row(Role::TabList)
        .with_label("Artifact view mode")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::all(2.0))
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_sidebar)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(7.0)
        .child(artifact_mode_pill(
            "artifact-mode-read",
            "Read",
            IconKind::Info,
            ArtifactViewMode::Read,
            state.artifact_view_mode == ArtifactViewMode::Read,
            hovered_test_id == Some("artifact-mode-read"),
            focused_test_id == Some("artifact-mode-read"),
            tokens,
        ))
        .child(artifact_mode_pill(
            "artifact-mode-split",
            "Split Edit",
            IconKind::Grid,
            ArtifactViewMode::SplitEdit,
            state.artifact_view_mode == ArtifactViewMode::SplitEdit,
            hovered_test_id == Some("artifact-mode-split"),
            focused_test_id == Some("artifact-mode-split"),
            tokens,
        ))
        .child(artifact_mode_pill(
            "artifact-mode-source",
            "Source",
            IconKind::Terminal,
            ArtifactViewMode::Source,
            state.artifact_view_mode == ArtifactViewMode::Source,
            hovered_test_id == Some("artifact-mode-source"),
            focused_test_id == Some("artifact-mode-source"),
            tokens,
        ));

    let saved_pill = Element::row(Role::Badge)
        .with_label("Saved")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.accent_soft)
        .with_border(Border::new(1.0, tokens.accent_border))
        .with_radius(6.0)
        .child(Element::icon(IconKind::Check, tokens.accent_text, 11.5))
        .child(label("Saved", 11.0, FontWeight::Medium, tokens.accent_text));

    let copy_hovered = hovered_test_id == Some("inspector-artifact-copy");
    let copy_focused = focused_test_id == Some("inspector-artifact-copy");
    let copy_btn = Element::row(Role::Button)
        .with_test_id("inspector-artifact-copy")
        .with_label("Copy artifact")
        .with_style(
            LayoutStyle::row()
                .w(26.0)
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(if copy_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(if copy_focused {
            Border::new(1.5, tokens.focus_ring)
        } else {
            Border::new(1.0, tokens.border_subtle)
        })
        .with_radius(6.0)
        .with_action(UiAction::ShowToast("Copied artifact to clipboard".to_string()))
        .with_focusable(true)
        .with_focused(copy_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Layers, tokens.text_secondary, 12.0));

    let comments_hovered = hovered_test_id == Some("inspector-artifact-comments");
    let comments_focused = focused_test_id == Some("inspector-artifact-comments");
    let comments_btn = Element::row(Role::Button)
        .with_test_id("inspector-artifact-comments")
        .with_label("Comments")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if comments_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(if comments_focused {
            Border::new(1.5, tokens.focus_ring)
        } else {
            Border::new(1.0, tokens.border_subtle)
        })
        .with_radius(6.0)
        .with_action(UiAction::ShowToast("No inline comments yet".to_string()))
        .with_focusable(true)
        .with_focused(comments_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::MessageSquare,
            tokens.text_secondary,
            11.5,
        ))
        .child(label(
            "Comments",
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ));

    let toolbar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(40.0)
                .px(14.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .child(segmented)
        .child(spacer())
        .child(saved_pill)
        .child(copy_btn)
        .child(comments_btn);

    let active_entry = entries.first();
    let active_content = active_entry
        .map(|e| e.content.as_str())
        .unwrap_or(GIFT_WRAPPING_DOC);
    let active_is_diff = active_entry.is_some_and(|e| e.is_diff);
    let read_max_w = if active_is_diff { 980.0 } else { 680.0 };
    let source_heading = if active_is_diff {
        "DIFF SOURCE"
    } else {
        "MARKDOWN SOURCE"
    };

    let content_area = match state.artifact_view_mode {
        ArtifactViewMode::Read => Element::column(Role::Region)
            .with_test_id("inspector-artifacts-view")
            .with_label("Artifact preview")
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .padding(Edges::new(28.0, 48.0, 20.0, 64.0))
                    .clip(),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().max_w(read_max_w))
                    .child(render_artifact_preview(
                        active_content,
                        active_is_diff,
                        tokens,
                    )),
            ),
        ArtifactViewMode::Source => Element::column(Role::Region)
            .with_test_id("inspector-artifacts-view")
            .with_label("Artifact source")
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .padding(Edges::all(20.0))
                    .clip(),
            )
            .child(build_source_editor_panel(
                active_content,
                active_is_diff,
                tokens,
            )),
        ArtifactViewMode::SplitEdit => Element::row(Role::Region)
            .with_test_id("inspector-artifacts-view")
            .with_label("Artifact split editor")
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .clip(),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .grow(1.0)
                            .min_w(0.0)
                            .h_full()
                            .padding(Edges::all(18.0))
                            .gap(10.0)
                            .clip(),
                    )
                    .with_background(tokens.bg_sidebar.with_alpha(0.55))
                    .child(label(
                        source_heading,
                        10.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    ))
                    .child(build_source_editor_panel(
                        active_content,
                        active_is_diff,
                        tokens,
                    )),
            )
            .child(
                Element::container(Role::Separator)
                    .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
                    .with_background(tokens.border_subtle),
            )
            .child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .grow(1.0)
                            .min_w(0.0)
                            .h_full()
                            .padding(Edges::all(24.0))
                            .gap(10.0)
                            .clip(),
                    )
                    .child(label(
                        "PREVIEW",
                        10.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    ))
                    .child(render_artifact_preview(
                        active_content,
                        active_is_diff,
                        tokens,
                    )),
            ),
    };

    let main_pane = Element::column(Role::TabPanel)
        .with_label("All artifacts")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .h_full()
                .clip(),
        )
        .with_background(tokens.bg_chat)
        .child(toolbar)
        .child(divider(tokens))
        .child(content_area)
        .child(build_followup_bar(
            state,
            task,
            tokens,
            hovered_test_id,
            focused_test_id,
        ));

    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .clip(),
        )
        .child(left_sidebar)
        .child(v_divider)
        .child(main_pane)
}

fn render_artifact_preview(content: &str, is_diff: bool, tokens: &ResolvedTokens) -> Element {
    if is_diff {
        return Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().clip())
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(8.0)
            .child(build_compact_diff_view(content, tokens));
    }
    render_artifact_markdown(content, tokens)
}

fn artifact_heading(level: u8, text: impl Into<String>, tokens: &ResolvedTokens) -> Element {
    let (size, weight, color) = match level {
        1 => (19.0, FontWeight::Bold, tokens.text_strong),
        2 => (14.5, FontWeight::SemiBold, tokens.text_strong),
        3 => (13.5, FontWeight::SemiBold, tokens.text_primary),
        _ => (13.0, FontWeight::SemiBold, tokens.text_primary),
    };
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.3,
            color,
            align: TextAlign::Left,
            wrap: true,
        },
    )
    .with_role(Role::Heading)
}

fn render_inline_markdown_row(
    line: &str,
    size: f32,
    color: Color,
    tokens: &ResolvedTokens,
) -> Element {
    let mut segments: Vec<(bool, String)> = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        let before = &rest[..start];
        let after_open = &rest[start + 1..];
        if let Some(end) = after_open.find('`') {
            if !before.is_empty() {
                segments.push((false, strip_inline_markdown(before)));
            }
            let code = &after_open[..end];
            if !code.is_empty() {
                segments.push((true, code.to_string()));
            }
            rest = &after_open[end + 1..];
        } else {
            break;
        }
    }
    if !rest.is_empty() {
        segments.push((false, strip_inline_markdown(rest)));
    }

    let has_code = segments.iter().any(|(is_code, _)| *is_code);
    if !has_code {
        return paragraph(
            strip_inline_markdown(line),
            size,
            color,
            tokens.line_height,
        );
    }

    let mut row = Element::row(Role::Region)
        .with_label(strip_inline_markdown(line))
        .with_style(LayoutStyle::row().w_full().align(Align::Center));

    for (is_code, text) in segments {
        if is_code {
            let chip = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .px(5.0)
                        .py(1.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(4.0)
                .child(Element::text(
                    text,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.25,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            row = row.child(chip);
        } else {
            row = row.child(Element::text(
                text,
                TextStyle {
                    font: FontKind::Sans,
                    size,
                    weight: FontWeight::Regular,
                    line_height: tokens.line_height,
                    color,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ));
        }
    }

    row
}

fn render_artifact_markdown(markdown: &str, tokens: &ResolvedTokens) -> Element {
    let blocks = parse_markdown(markdown);
    let mut root = vstack(14.0).with_style(LayoutStyle::column().w_full().gap(14.0));
    let mut current_section: Option<Element> = None;

    for block in blocks {
        let is_heading = matches!(block, MdBlock::Heading { .. });
        let el = match block {
            MdBlock::Heading { level, text } => {
                artifact_heading(level, strip_inline_markdown(&text), tokens)
            }
            MdBlock::Paragraph(text) => {
                render_inline_markdown_row(&text, 13.0, tokens.text_primary, tokens)
            }
            MdBlock::BulletList(items) => {
                let mut list = Element::column(Role::List)
                    .with_style(LayoutStyle::column().w_full().gap(6.0));
                for item in items {
                    let dot = Element::container(Role::Region)
                        .with_style(
                            LayoutStyle::default()
                                .w(5.0)
                                .h(5.0)
                                .margin(Edges::new(7.0, 0.0, 0.0, 2.0))
                                .shrink(0.0),
                        )
                        .with_background(tokens.text_muted)
                        .with_radius(2.5);

                    let clean_label = strip_inline_markdown(&item);
                    let row = if let Some((lead, rest)) = split_leading_bold(&item) {
                        let clean_rest = strip_inline_markdown(rest);
                        Element::row(Role::ListItem)
                            .with_label(clean_label)
                            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Start))
                            .child(dot)
                            .child(
                                Element::row(Role::Region)
                                    .with_style(
                                        LayoutStyle::row()
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .align(Align::Start),
                                    )
                                    .child(Element::text(
                                        lead,
                                        TextStyle {
                                            font: FontKind::Sans,
                                            size: 13.0,
                                            weight: FontWeight::SemiBold,
                                            line_height: tokens.line_height,
                                            color: tokens.text_strong,
                                            align: TextAlign::Left,
                                            wrap: false,
                                        },
                                    ))
                                    .child(
                                        paragraph(
                                            clean_rest,
                                            13.0,
                                            tokens.text_primary,
                                            tokens.line_height,
                                        )
                                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                                    ),
                            )
                    } else {
                        Element::row(Role::ListItem)
                            .with_label(clean_label.clone())
                            .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Start))
                            .child(dot)
                            .child(
                                Element::column(Role::Region)
                                    .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
                                    .child(render_inline_markdown_row(
                                        &item,
                                        13.0,
                                        tokens.text_primary,
                                        tokens,
                                    )),
                            )
                    };
                    list = list.child(row);
                }
                list
            }
            MdBlock::CodeBlock { lang, code } => {
                let code_bg = match tokens.theme {
                    ThemeMode::Dark => tokens.bg_sidebar,
                    ThemeMode::Light => tokens.bg_composer,
                };
                let mut box_el = Element::column(Role::CodeBlock)
                    .with_label(lang.as_deref().unwrap_or("code"))
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(12.0, 8.0))
                            .gap(4.0),
                    )
                    .with_background(code_bg)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(tokens.radius_md);

                if let Some(language) = lang {
                    box_el = box_el.child(hstack(6.0).child(badge(language, Tone::Muted, tokens)));
                }
                box_el.child(mono_line(code, tokens.size_sm, tokens.text_primary))
            }
            MdBlock::Alert { kind, text } => {
                let clean = strip_inline_markdown(&text);
                let (title, tone, icon) = match kind {
                    AlertKind::Note => ("Note", Tone::Accent, IconKind::Info),
                    AlertKind::Tip => ("Tip", Tone::Success, IconKind::Sparkle),
                    AlertKind::Important => ("Important", Tone::Merged, IconKind::Bolt),
                    AlertKind::Warning => ("Warning", Tone::Warning, IconKind::AlertTriangle),
                    AlertKind::Caution => ("Caution", Tone::Danger, IconKind::AlertTriangle),
                };
                let (bg, border, fg) = tone.colors(tokens);
                let bar = Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(3.0).shrink(0.0))
                    .with_background(tone.dot_color(tokens));
                let header = hstack(6.0)
                    .child(Element::icon(icon, fg, 13.0))
                    .child(label(title, tokens.size_sm, FontWeight::SemiBold, fg));
                let mut content = Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .grow(1.0)
                            .padding(Edges::xy(10.0, 7.0))
                            .gap(3.0),
                    )
                    .child(header);
                if !clean.is_empty() {
                    content = content.child(paragraph(
                        &clean,
                        tokens.size_sm,
                        tokens.text_primary,
                        tokens.line_height,
                    ));
                }
                let alert_label = if clean.is_empty() {
                    title.to_string()
                } else {
                    format!("{title}: {clean}")
                };
                Element::row(Role::Alert)
                    .with_label(alert_label)
                    .with_style(LayoutStyle::row().w_full().align(Align::Stretch).clip())
                    .with_background(bg)
                    .with_border(Border::new(1.0, border))
                    .with_radius(tokens.radius_md)
                    .child(bar)
                    .child(content)
            }
            MdBlock::Divider => divider(tokens),
        };

        if is_heading {
            if let Some(sec) = current_section.take() {
                root = root.child(sec);
            }
            current_section = Some(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(6.0))
                    .child(el),
            );
        } else if let Some(sec) = current_section.take() {
            current_section = Some(sec.child(el));
        } else {
            root = root.child(el);
        }
    }

    if let Some(sec) = current_section {
        root = root.child(sec);
    }

    root
}

fn split_leading_bold(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start();
    let after_open = trimmed.strip_prefix("**")?;
    let end = after_open.find("**")?;
    let bold_part = &after_open[..end];
    if bold_part.is_empty() {
        return None;
    }
    let rest = &after_open[end + 2..];
    Some((bold_part, rest))
}

fn strip_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;
    while i < len {
        if i + 1 < len && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(close) = find_double_char(&chars, i + 2, '*') {
                for &c in &chars[i + 2..close] {
                    out.push(c);
                }
                i = close + 2;
                continue;
            }
        }
        if chars[i] == '`' {
            if let Some(close) = chars[i + 1..].iter().position(|&c| c == '`') {
                let end = i + 1 + close;
                for &c in &chars[i + 1..end] {
                    out.push(c);
                }
                i = end + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_double_char(chars: &[char], start: usize, target: char) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == target && chars[j + 1] == target {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn build_source_editor_panel(content: &str, is_diff: bool, tokens: &ResolvedTokens) -> Element {
    let mut panel = Element::column(Role::CodeBlock)
        .with_label(if is_diff { "diff" } else { "markdown" })
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(14.0, 12.0))
                .gap(3.0),
        )
        .with_background(tokens.bg_sidebar)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0);

    for (idx, line) in content.lines().enumerate() {
        let num = Element::text(
            format!("{}", idx + 1),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_muted.with_alpha(0.65),
                align: TextAlign::Right,
                wrap: false,
            },
        )
        .with_style(LayoutStyle::default().w(24.0).shrink(0.0));

        let (text_color, row_bg) = if is_diff {
            if line.starts_with("diff --git") || line.starts_with("+++") || line.starts_with("---") {
                (tokens.text_strong, tokens.bg_surface.with_alpha(0.65))
            } else if line.starts_with("@@") {
                (tokens.accent_text, tokens.accent_soft.with_alpha(0.65))
            } else if line.starts_with('+') {
                (tokens.success, tokens.success.with_alpha(0.11))
            } else if line.starts_with('-') {
                (tokens.danger, tokens.danger.with_alpha(0.11))
            } else {
                (tokens.text_secondary, Color::TRANSPARENT)
            }
        } else if line.starts_with('#') {
            (tokens.accent_text, Color::TRANSPARENT)
        } else {
            (tokens.text_primary, Color::TRANSPARENT)
        };

        let mut row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(12.0).align(Align::Start))
            .child(num)
            .child(
                mono_line(if line.is_empty() { " " } else { line }, 12.0, text_color)
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            );

        if row_bg.a > 0.0 {
            row = row.with_background(row_bg).with_radius(4.0);
        }

        panel = panel.child(row);
    }

    panel
}

#[allow(clippy::too_many_arguments)]
fn artifact_mode_pill(
    test_id: &str,
    text: &str,
    icon: IconKind,
    mode: ArtifactViewMode,
    active: bool,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let bg = if active {
        tokens.bg_surface_active
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let fg = if active {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };

    let mut btn = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(5.0)
        .with_action(UiAction::SetArtifactViewMode(mode))
        .with_focusable(true)
        .with_focused(focused)
        .with_selected(active)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 11.5))
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if bg.a > 0.0 {
        btn = btn.with_background(bg);
    }
    if focused {
        btn = btn.with_border(Border::new(1.5, tokens.focus_ring));
    }
    btn
}

fn mini_pill(text: &str, bg: Color, fg: Color) -> Element {
    Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .py(1.5)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(4.0)
        .child(label(text, 10.0, FontWeight::Medium, fg))
}

fn build_center_body(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let (padding, inner) = match state.inspector_tab {
        InspectorTab::Activity => (
            Edges::new(28.0, 28.0, 16.0, 28.0),
            build_activity_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
        InspectorTab::Diff => (
            Edges::new(10.0, 18.0, 4.0, 18.0),
            build_diff_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
        InspectorTab::Impact => (
            Edges::new(14.0, 16.0, 8.0, 16.0),
            build_impact_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
        InspectorTab::ReviewGuide => (
            Edges::new(24.0, 28.0, 16.0, 28.0),
            build_review_guide_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
        InspectorTab::Artifacts => (
            Edges::zero(),
            build_artifacts_tab(state, task, tokens, hovered_test_id, focused_test_id),
        ),
    };

    Element::column(Role::TabPanel)
        .with_label(state.inspector_tab.label())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .padding(padding)
                .align(Align::Center)
                .clip(),
        )
        .child(inner)
}

fn build_activity_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let raw_summary = task
        .map(|t| t.latest_summary.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_demo {
            "Reading through how the sprites are drawn."
        } else {
            "No activity summary yet."
        });
    let summary_text = normalize_summary_text(raw_summary);

    let headline_text = task
        .map(|t| t.title.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Thread activity")
        .to_string();

    let live_text = task
        .and_then(|t| {
            state
                .live_activity
                .get(&t.id)
                .map(String::as_str)
                .or(t.current_activity.as_deref())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_demo {
            "Checking the sprite markup"
        } else {
            "Working…"
        });

    let goal_text = task
        .map(|t| t.goal.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_demo {
            "Make sure every sprite has a sensible text alternative."
        } else {
            "No goal specified."
        });

    let detail_text = if summary_text == headline_text {
        task.and_then(|t| t.block_note.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(live_text)
            .to_string()
    } else {
        summary_text.clone()
    };

    let task_notes: Vec<&String> = task
        .and_then(|t| state.task_notes.get(&t.id))
        .map(|notes| notes.iter().collect())
        .unwrap_or_default();

    let is_active = task.is_some_and(|t| t.status.is_active());
    let is_ready = task.is_some_and(|t| {
        matches!(
            t.status,
            OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
        )
    });

    let breakdown_pill = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .px(8.0)
                .py(2.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat.with_alpha(0.35))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(Element::icon(IconKind::Sparkle, tokens.text_secondary, 10.0))
        .child(label(
            "Quick breakdown",
            10.5,
            FontWeight::Medium,
            tokens.text_secondary,
        ));

    let eyebrow_row = hstack(8.0)
        .child(label(
            "WHAT IT'S BEEN UP TO",
            10.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(breakdown_pill);

    let headline = Element::text(
        headline_text,
        TextStyle {
            font: FontKind::Sans,
            size: 14.5,
            weight: FontWeight::SemiBold,
            line_height: 1.38,
            color: tokens.text_strong,
            align: TextAlign::Left,
            wrap: true,
        },
    );

    let mut summary_card = Element::column(Role::Region)
        .with_test_id("inspector-summary-card")
        .with_label("Activity summary")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::all(20.0))
                .gap(14.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(12.0)
        .child(eyebrow_row)
        .child(headline);

    if is_active {
        let live_strip = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(14.0, 11.0))
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(tokens.accent_color.with_alpha(0.08))
            .with_border(Border::new(1.0, tokens.accent_border))
            .with_radius(8.0)
            .child(Element::icon(IconKind::Refresh, tokens.accent_text, 12.0))
            .child(label(
                "RIGHT NOW",
                10.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ))
            .child(
                paragraph(live_text, 12.5, tokens.text_primary, 1.35)
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            );

        let timeline_dot = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(18.0)
                    .h(18.0)
                    .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.accent_soft)
            .with_radius(9.0)
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(tokens.accent_text)
                    .with_radius(3.0),
            );

        let timeline_copy = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
            .child(label(
                "WORKING",
                10.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ))
            .child(paragraph(&detail_text, 12.5, tokens.text_primary, 1.4));

        summary_card = summary_card.child(live_strip).child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(10.0).align(Align::Start))
                .child(timeline_dot)
                .child(timeline_copy),
        );
    } else if is_ready {
        let ready_dot = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(20.0)
                    .h(20.0)
                    .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.success.with_alpha(0.14))
            .with_border(Border::new(1.0, tokens.success.with_alpha(0.45)))
            .with_radius(10.0)
            .child(Element::icon(IconKind::Check, tokens.success, 10.5));

        let ready_label = if task.is_some_and(|t| t.status == OrchTaskStatus::Completed) {
            "COMPLETED"
        } else {
            "READY TO SHIP"
        };

        let ready_copy = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
            .child(label(
                ready_label,
                10.0,
                FontWeight::SemiBold,
                tokens.text_muted,
            ))
            .child(paragraph(&detail_text, 12.5, tokens.text_secondary, 1.42));

        summary_card = summary_card.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(10.0).align(Align::Start))
                .child(ready_dot)
                .child(ready_copy),
        );
    } else {
        let (st_label, st_tone) = task
            .map(task_badge_for)
            .unwrap_or(("Paused", Tone::Muted));
        let st_color = st_tone.dot_color(tokens);
        let status_dot_box = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(18.0)
                    .h(18.0)
                    .margin(Edges::new(1.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(st_color.with_alpha(0.16))
            .with_radius(9.0)
            .child(status_dot(st_tone, 6.0, tokens));

        let status_copy = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0).gap(3.0))
            .child(label(
                st_label.to_uppercase(),
                10.0,
                FontWeight::SemiBold,
                st_color,
            ))
            .child(paragraph(&detail_text, 12.5, tokens.text_secondary, 1.42));

        summary_card = summary_card.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(10.0).align(Align::Start))
                .child(status_dot_box)
                .child(status_copy),
        );
    }

    let goal_bar = Element::row(Role::Region)
        .with_test_id("inspector-goal-bar")
        .with_label(format!("Goal: {goal_text}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(16.0, 11.0))
                .gap(12.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface.with_alpha(0.7))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(label(
            "GOAL",
            10.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(
            paragraph(goal_text, 12.0, tokens.text_secondary, 1.4)
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );

    let live_messages = task
        .and_then(|t| state.task_messages.get(&t.id))
        .filter(|msgs| !msgs.is_empty());

    let dialogue_count = live_messages.map_or(2, Vec::len) + task_notes.len();
    let dialogue_label = format!("Show full dialogue ({dialogue_count})");

    let toggle_hovered = hovered_test_id == Some("inspector-dialogue-toggle");
    let toggle_focused = focused_test_id == Some("inspector-dialogue-toggle");
    let toggle_chevron = if state.inspector_dialogue_expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let toggle_border = if toggle_focused {
        Border::new(1.5, tokens.focus_ring)
    } else if toggle_hovered {
        Border::new(1.0, tokens.border_medium)
    } else {
        Border::new(1.0, tokens.border_subtle)
    };

    let mut dialogue_btn = Element::row(Role::Button)
        .with_test_id("inspector-dialogue-toggle")
        .with_label(dialogue_label.clone())
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(12.0)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(toggle_border)
        .with_radius(8.0)
        .with_action(UiAction::ToggleInspectorDialogue)
        .with_focusable(true)
        .with_focused(toggle_focused)
        .with_selected(state.inspector_dialogue_expanded)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(toggle_chevron, tokens.text_muted, 10.0))
        .child(Element::icon(
            IconKind::MessageSquare,
            tokens.text_muted,
            11.0,
        ))
        .child(label(
            dialogue_label,
            11.5,
            FontWeight::Medium,
            tokens.text_secondary,
        ));

    if toggle_hovered {
        dialogue_btn = dialogue_btn.with_background(tokens.bg_surface_hover);
    }

    let dialogue_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(dialogue_btn);

    let mut inner = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().max_w(760.0).gap(12.0))
        .child(summary_card)
        .child(goal_bar);

    if !task_notes.is_empty() {
        let mut notes_card = Element::column(Role::Region)
            .with_test_id("inspector-followup-notes")
            .with_label("Follow-up notes")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::all(14.0))
                    .gap(10.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.accent_border))
            .with_radius(10.0)
            .child(label(
                "FOLLOW-UPS",
                10.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ));

        for (idx, note) in task_notes.iter().enumerate() {
            if idx > 0 {
                notes_card = notes_card.child(divider(tokens));
            }
            let note_row = Element::row(Role::ListItem)
                .with_test_id(format!("inspector-followup-note-{idx}"))
                .with_label((*note).clone())
                .with_style(LayoutStyle::row().w_full().gap(10.0).align(Align::Start))
                .child(label(
                    "YOU",
                    10.0,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                ))
                .child(
                    paragraph((*note).as_str(), 12.5, tokens.text_primary, 1.4)
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                );
            notes_card = notes_card.child(note_row);
        }

        inner = inner.child(notes_card);
    }

    inner = inner.child(dialogue_row);

    if state.inspector_dialogue_expanded {
        let mut dialogue_card = Element::column(Role::Region)
            .with_test_id("inspector-dialogue-card")
            .with_label("Full dialogue")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::all(16.0))
                    .gap(12.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(10.0);

        if let Some(msgs) = live_messages {
            for (idx, msg) in msgs.iter().enumerate() {
                if idx > 0 {
                    dialogue_card = dialogue_card.child(divider(tokens));
                }
                let role_upper = if msg.role.trim().is_empty() {
                    "AGENT".to_string()
                } else {
                    msg.role.trim().to_ascii_uppercase()
                };
                let is_assistant = matches!(
                    msg.role.to_ascii_lowercase().as_str(),
                    "assistant" | "roger" | "agent"
                );
                let role_color = if is_assistant {
                    tokens.accent_text
                } else {
                    tokens.text_muted
                };
                let content_text = if msg.content.trim().is_empty() {
                    "(empty message)"
                } else {
                    msg.content.as_str()
                };
                dialogue_card = dialogue_card.child(
                    Element::column(Role::Region)
                        .with_test_id(format!("inspector-dialogue-msg-{idx}"))
                        .with_style(LayoutStyle::column().w_full().gap(4.0))
                        .child(label(role_upper, 10.0, FontWeight::SemiBold, role_color))
                        .child(paragraph(content_text, 12.0, tokens.text_primary, 1.45)),
                );
            }
        } else {
            let user_turn = Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(4.0))
                .child(label(
                    "USER",
                    10.0,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                ))
                .child(paragraph(goal_text, 12.0, tokens.text_primary, 1.45));

            let assistant_turn = Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(4.0))
                .child(label(
                    "ROGER",
                    10.0,
                    FontWeight::SemiBold,
                    tokens.accent_text,
                ))
                .child(paragraph(
                    format!("{detail_text} {live_text}."),
                    12.0,
                    tokens.text_primary,
                    1.45,
                ));

            dialogue_card = dialogue_card
                .child(user_turn)
                .child(divider(tokens))
                .child(assistant_turn);
        }

        for note in &task_notes {
            dialogue_card = dialogue_card.child(divider(tokens)).child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(4.0))
                    .child(label(
                        "YOU",
                        10.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    ))
                    .child(paragraph((*note).as_str(), 12.0, tokens.text_primary, 1.45)),
            );
        }

        inner = inner.child(dialogue_card);
    }

    inner
}

fn extract_file_diff_chunk<'a>(raw_diff: &'a str, file_path: &str) -> &'a str {
    let mut sections = raw_diff.split("diff --git ");
    let _preamble = sections.next();
    for section in sections {
        let header_line = section.lines().next().unwrap_or("");
        if header_line.contains(file_path) {
            return section
                .find("\n@@")
                .map(|idx| &section[idx + 1..])
                .unwrap_or(section);
        }
    }
    raw_diff
}

fn build_diff_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();

    if let Some(diff) = task.and_then(|t| state.task_diffs.get(&t.id)) {
        if diff.available {
            if !diff.files.is_empty() {
                let mut col = Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().max_w(1220.0).gap(10.0));
                for (idx, file) in diff.files.iter().take(24).enumerate() {
                    let (dir_name, file_name) = split_file_path(&file.path);
                    let chunk = extract_file_diff_chunk(&diff.raw_diff, &file.path);
                    col = col.child(build_diff_file_card(
                        idx,
                        file_name,
                        dir_name,
                        file.additions as u64,
                        file.deletions as u64,
                        chunk,
                        state,
                        tokens,
                        hovered_test_id,
                        focused_test_id,
                    ));
                }
                return col;
            }
            if !diff.raw_diff.trim().is_empty() {
                let card = build_diff_file_card(
                    0,
                    "changes.diff",
                    ".",
                    0,
                    0,
                    &diff.raw_diff,
                    state,
                    tokens,
                    hovered_test_id,
                    focused_test_id,
                );
                return Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().max_w(1220.0).gap(12.0))
                    .child(card);
            }
            return Element::column(Role::Region)
                .with_test_id("inspector-diff-empty")
                .with_label("No diff changes")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .max_w(760.0)
                        .padding(Edges::all(24.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(10.0)
                .child(Element::icon(IconKind::GitCompare, tokens.text_muted, 18.0))
                .child(label(
                    "No diff changes for this thread",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(paragraph(
                    if diff.summary.is_empty() {
                        "Working tree matches the base branch."
                    } else {
                        diff.summary.as_str()
                    },
                    12.0,
                    tokens.text_muted,
                    1.4,
                ));
        } else if !is_demo {
            return Element::column(Role::Region)
                .with_test_id("inspector-diff-empty")
                .with_label("No diff available")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .max_w(760.0)
                        .padding(Edges::all(24.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(10.0)
                .child(Element::icon(IconKind::GitCompare, tokens.text_muted, 18.0))
                .child(label(
                    "No diff available for this thread",
                    13.0,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(paragraph(
                    diff.error
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("This thread has no git worktree diff yet."),
                    12.0,
                    tokens.text_muted,
                    1.4,
                ));
        }
    }

    let is_fruit_1 = is_demo && task.is_some_and(|t| t.id == "otask_fruit_1");

    if is_fruit_1 {
        let cart_card = build_diff_file_card(
            0,
            "cart.js",
            "src",
            11,
            3,
            FRUIT1_CART_DIFF,
            state,
            tokens,
            hovered_test_id,
            focused_test_id,
        );
        let test_card = build_diff_file_card(
            1,
            "cart.test.js",
            "tests",
            22,
            4,
            FRUIT1_TEST_DIFF,
            state,
            tokens,
            hovered_test_id,
            focused_test_id,
        );
        return Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().max_w(1220.0).gap(10.0))
            .child(cart_card)
            .child(test_card);
    }

    let diff_artifact = task.and_then(|t| {
        state
            .artifacts_for_task(&t.id)
            .into_iter()
            .find(|a| a.kind == "diff" && a.content.as_deref().is_some_and(|c| !c.trim().is_empty()))
    });

    if !is_demo && diff_artifact.is_none() {
        let expecting_diff =
            task.is_some_and(|t| t.branch.is_some() || t.worktree_path.is_some() || t.changed_code);
        let msg = if expecting_diff {
            "Loading git diff from roger-backend…"
        } else {
            "No diff available for this thread"
        };
        return Element::column(Role::Region)
            .with_test_id("inspector-diff-empty")
            .with_label(msg)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .max_w(760.0)
                    .padding(Edges::all(24.0))
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(10.0)
            .child(Element::icon(IconKind::GitCompare, tokens.text_muted, 18.0))
            .child(label(msg, 13.0, FontWeight::SemiBold, tokens.text_strong));
    }

    let (file_name, dir_name, insertions, deletions, diff_text) = if let Some(art) = diff_artifact {
        let path = art.path.as_deref().unwrap_or("src/cart.js");
        let (dir, name) = split_file_path(path);
        let ins = art
            .metadata
            .get("insertions")
            .and_then(|v| v.as_u64())
            .unwrap_or(11);
        let dels = art
            .metadata
            .get("deletions")
            .and_then(|v| v.as_u64())
            .unwrap_or(3);
        (
            name,
            dir,
            ins,
            dels,
            art.content.as_deref().unwrap_or(SAMPLE_DIFF),
        )
    } else {
        ("sprites.js", "src", 11, 3, SAMPLE_DIFF)
    };

    let card = build_diff_file_card(
        0,
        file_name,
        dir_name,
        insertions,
        deletions,
        diff_text,
        state,
        tokens,
        hovered_test_id,
        focused_test_id,
    );

    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().max_w(1220.0).gap(12.0))
        .child(card)
}

#[allow(clippy::too_many_arguments)]
fn build_diff_file_card(
    idx: usize,
    file_name: &str,
    dir_name: &str,
    insertions: u64,
    deletions: u64,
    diff_text: &str,
    state: &AppState,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_dark = tokens.theme == ThemeMode::Dark;
    let file_path = format!("{dir_name}/{file_name}");
    let collapsed = state.collapsed_diff_files.contains(&file_path);
    let toggle_id = format!("diff-file-toggle-{idx}");
    let copy_id = format!("diff-file-copy-{idx}");
    let is_hovered = hovered_test_id == Some(toggle_id.as_str());
    let is_focused = focused_test_id == Some(toggle_id.as_str());
    let copy_hovered = hovered_test_id == Some(copy_id.as_str());
    let copy_focused = focused_test_id == Some(copy_id.as_str());
    let chevron = if collapsed {
        IconKind::ChevronRight
    } else {
        IconKind::ChevronDown
    };

    let add_stat_color = if is_dark {
        Color::from_rgba8(0x3f, 0xb9, 0x50, 0xff)
    } else {
        Color::from_rgba8(0x1a, 0x7f, 0x37, 0xff)
    };
    let del_stat_color = if is_dark {
        Color::from_rgba8(0xf8, 0x51, 0x49, 0xff)
    } else {
        Color::from_rgba8(0xcf, 0x22, 0x2e, 0xff)
    };
    let neutral_stat_color = if is_dark {
        Color::rgba(1.0, 1.0, 1.0, 0.14)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.12)
    };

    let total = insertions + deletions;
    let (add_blocks, del_blocks) = if total == 0 {
        (0usize, 0usize)
    } else {
        let mut add_b = ((insertions as f64 / total as f64) * 5.0).round() as usize;
        let mut del_b = ((deletions as f64 / total as f64) * 5.0).round() as usize;
        if insertions > 0 && add_b == 0 {
            add_b = 1;
        }
        if deletions > 0 && del_b == 0 {
            del_b = 1;
        }
        while add_b + del_b > 5 {
            if add_b >= del_b && add_b > 1 {
                add_b -= 1;
            } else if del_b > 1 {
                del_b -= 1;
            } else {
                break;
            }
        }
        (add_b, del_b)
    };

    let mut stat_squares = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(1.5).shrink(0.0));
    for sq_idx in 0..5 {
        let sq_color = if sq_idx < add_blocks {
            add_stat_color
        } else if sq_idx < add_blocks + del_blocks {
            del_stat_color
        } else {
            neutral_stat_color
        };
        stat_squares = stat_squares.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(sq_color)
                .with_radius(1.5),
        );
    }

    let mut toggle_btn = Element::row(Role::Button)
        .with_test_id(toggle_id)
        .with_label(format!("{file_name} {dir_name} +{insertions} -{deletions}"))
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(4.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .with_radius(4.0)
        .with_action(UiAction::ToggleDiffFile(file_path.clone()))
        .with_focusable(true)
        .with_focused(is_focused)
        .with_selected(!collapsed)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(chevron, tokens.text_secondary, 13.0))
        .child(Element::icon(
            IconKind::FileText,
            tokens.text_secondary,
            13.0,
        ))
        .child(Element::text(
            file_name,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(Element::text(
            dir_name,
            TextStyle {
                font: FontKind::Mono,
                size: 10.5,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        ));

    if is_hovered {
        toggle_btn = toggle_btn.with_background(tokens.bg_surface_hover);
    }
    if is_focused {
        toggle_btn = toggle_btn.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let mut copy_btn = Element::row(Role::Button)
        .with_test_id(copy_id)
        .with_label(format!("Copy path {file_path}"))
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(5.0)
        .with_action(UiAction::ShowToast(format!("Copied path {file_path}")))
        .with_focusable(true)
        .with_focused(copy_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::Layers,
            if copy_hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
            12.0,
        ));

    if copy_hovered {
        copy_btn = copy_btn.with_background(tokens.bg_surface_hover);
    }
    if copy_focused {
        copy_btn = copy_btn.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let meta_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
        .child(Element::text(
            format!("+{insertions}"),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: add_stat_color,
                align: TextAlign::Right,
                wrap: false,
            },
        ))
        .child(Element::text(
            format!("-{deletions}"),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: del_stat_color,
                align: TextAlign::Right,
                wrap: false,
            },
        ))
        .child(stat_squares)
        .child(copy_btn);

    let header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(32.0)
                .px(8.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .child(toggle_btn)
        .child(meta_row);

    let card_bg = if is_dark {
        Color::from_rgba8(0x14, 0x15, 0x19, 0xff)
    } else {
        Color::from_rgba8(0xff, 0xff, 0xff, 0xff)
    };

    let mut card = Element::column(Role::Region)
        .with_label(format!("File diff: {file_path}"))
        .with_style(LayoutStyle::column().w_full().clip())
        .with_background(card_bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(header);

    if !collapsed {
        card = card
            .child(divider(tokens))
            .child(build_compact_diff_view(diff_text, tokens));
    }

    card
}

struct SyntaxPalette {
    base: Color,
    keyword: Color,
    string: Color,
    number: Color,
    function: Color,
    ident: Color,
    comment: Color,
}

fn syntax_palette(dark: bool) -> SyntaxPalette {
    if dark {
        SyntaxPalette {
            base: Color::from_rgba8(0xd4, 0xd8, 0xe0, 0xff),
            keyword: Color::from_rgba8(0x56, 0x9c, 0xd6, 0xff),
            string: Color::from_rgba8(0xce, 0x91, 0x78, 0xff),
            number: Color::from_rgba8(0xb5, 0xce, 0xa8, 0xff),
            function: Color::from_rgba8(0xdc, 0xdc, 0xaa, 0xff),
            ident: Color::from_rgba8(0x9c, 0xdc, 0xfe, 0xff),
            comment: Color::from_rgba8(0x6a, 0x99, 0x55, 0xff),
        }
    } else {
        SyntaxPalette {
            base: Color::from_rgba8(0x1f, 0x23, 0x28, 0xff),
            keyword: Color::from_rgba8(0xb3, 0x1d, 0x28, 0xff),
            string: Color::from_rgba8(0x0a, 0x30, 0x69, 0xff),
            number: Color::from_rgba8(0x05, 0x50, 0xae, 0xff),
            function: Color::from_rgba8(0x66, 0x39, 0xba, 0xff),
            ident: Color::from_rgba8(0x05, 0x50, 0xae, 0xff),
            comment: Color::from_rgba8(0x57, 0x60, 0x6a, 0xff),
        }
    }
}

fn is_syntax_keyword(word: &str) -> bool {
    matches!(
        word,
        "export"
            | "import"
            | "from"
            | "const"
            | "let"
            | "var"
            | "function"
            | "return"
            | "if"
            | "else"
            | "for"
            | "of"
            | "in"
            | "while"
            | "match"
            | "fn"
            | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "use"
            | "true"
            | "false"
            | "null"
            | "undefined"
            | "new"
            | "async"
            | "await"
    )
}

fn push_colored_span(spans: &mut Vec<(String, Color)>, slice: &str, color: Color) {
    if slice.is_empty() {
        return;
    }
    if let Some((last_text, last_color)) = spans.last_mut() {
        if *last_color == color {
            last_text.push_str(slice);
            return;
        }
    }
    spans.push((slice.to_string(), color));
}

fn find_closing_quote(line: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut j = start + 1;
    while j < len {
        if bytes[j] == b'\\' {
            j += 1;
            if j < len {
                if let Some(ch) = line[j..].chars().next() {
                    j += ch.len_utf8();
                }
            }
            continue;
        }
        if bytes[j] == quote {
            return Some(j + 1);
        }
        if let Some(ch) = line[j..].chars().next() {
            j += ch.len_utf8();
        } else {
            break;
        }
    }
    None
}

fn tokenize_code_spans(line: &str, dark: bool) -> Vec<(String, Color)> {
    let palette = syntax_palette(dark);
    let mut spans: Vec<(String, Color)> = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            push_colored_span(&mut spans, &line[i..], palette.comment);
            break;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let end = line[i + 2..]
                .find("*/")
                .map(|rel| i + 2 + rel + 2)
                .unwrap_or(len);
            push_colored_span(&mut spans, &line[i..end], palette.comment);
            i = end;
            continue;
        }
        if b == b'\'' || b == b'"' || b == b'`' {
            if let Some(end) = find_closing_quote(line, i, b) {
                push_colored_span(&mut spans, &line[i..end], palette.string);
                i = end;
                continue;
            }
            if b != b'\'' {
                push_colored_span(&mut spans, &line[i..], palette.string);
                break;
            }
            push_colored_span(&mut spans, &line[i..i + 1], palette.base);
            i += 1;
            continue;
        }
        if b.is_ascii_digit() {
            let mut j = i + 1;
            while j < len {
                let nb = bytes[j];
                if nb.is_ascii_alphanumeric()
                    || nb == b'_'
                    || (nb == b'.' && j + 1 < len && bytes[j + 1].is_ascii_digit())
                {
                    j += 1;
                } else {
                    break;
                }
            }
            push_colored_span(&mut spans, &line[i..j], palette.number);
            i = j;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let mut j = i + 1;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'$')
            {
                j += 1;
            }
            let word = &line[i..j];
            let color = if is_syntax_keyword(word) {
                palette.keyword
            } else {
                let mut k = j;
                while k < len && (bytes[k] == b' ' || bytes[k] == b'\t') {
                    k += 1;
                }
                if k < len && bytes[k] == b'(' {
                    palette.function
                } else {
                    palette.ident
                }
            };
            push_colored_span(&mut spans, word, color);
            i = j;
            continue;
        }
        if let Some(ch) = line[i..].chars().next() {
            let end = i + ch.len_utf8();
            push_colored_span(&mut spans, &line[i..end], palette.base);
            i = end;
        } else {
            break;
        }
    }

    spans
}

fn diff_line_code_body(line: &DiffLine) -> &str {
    match line.kind {
        DiffLineKind::Added => line.text.strip_prefix('+').unwrap_or(&line.text),
        DiffLineKind::Removed => line.text.strip_prefix('-').unwrap_or(&line.text),
        DiffLineKind::Context => line.text.strip_prefix(' ').unwrap_or(&line.text),
        _ => &line.text,
    }
}

fn tokenize_inline_diff(text: &str) -> Vec<(&str, usize, usize)> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if ch.is_alphanumeric() || ch == '_' {
            let mut end = start + ch.len_utf8();
            chars.next();
            while let Some(&(idx, next_ch)) = chars.peek() {
                if next_ch.is_alphanumeric() || next_ch == '_' {
                    end = idx + next_ch.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push((&text[start..end], start, end));
        } else if ch.is_whitespace() {
            let mut end = start + ch.len_utf8();
            chars.next();
            while let Some(&(idx, next_ch)) = chars.peek() {
                if next_ch.is_whitespace() {
                    end = idx + next_ch.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push((&text[start..end], start, end));
        } else {
            let end = start + ch.len_utf8();
            chars.next();
            tokens.push((&text[start..end], start, end));
        }
    }
    tokens
}

fn merge_byte_ranges(ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ranges.len() <= 1 {
        return ranges;
    }
    let mut merged = vec![ranges[0]];
    for (start, end) in ranges.into_iter().skip(1) {
        if let Some(prev) = merged.last_mut() {
            if start <= prev.1 {
                prev.1 = prev.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

type ByteRanges = Vec<(usize, usize)>;

fn compute_inline_pair_ranges(
    old_text: &str,
    new_text: &str,
) -> (ByteRanges, ByteRanges, f32) {
    if old_text.is_empty()
        || new_text.is_empty()
        || old_text == new_text
        || old_text.len() > 600
        || new_text.len() > 600
    {
        return (Vec::new(), Vec::new(), 0.0);
    }

    let old_tokens = tokenize_inline_diff(old_text);
    let new_tokens = tokenize_inline_diff(new_text);

    let min_len = old_tokens.len().min(new_tokens.len());
    let mut prefix = 0usize;
    while prefix < min_len && old_tokens[prefix].0 == new_tokens[prefix].0 {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < min_len - prefix
        && old_tokens[old_tokens.len() - 1 - suffix].0
            == new_tokens[new_tokens.len() - 1 - suffix].0
    {
        suffix += 1;
    }

    let old_mid = &old_tokens[prefix..old_tokens.len() - suffix];
    let new_mid = &new_tokens[prefix..new_tokens.len() - suffix];

    if old_mid.is_empty() && new_mid.is_empty() {
        return (Vec::new(), Vec::new(), 1.0);
    }

    let mut common_chars = 0usize;
    for tok in &old_tokens[..prefix] {
        common_chars += tok.0.len();
    }
    for idx in 0..suffix {
        common_chars += old_tokens[old_tokens.len() - 1 - idx].0.len();
    }

    let max_chars = old_text.trim().len().max(new_text.trim().len());
    if old_mid.len() > 260 || new_mid.len() > 260 {
        let ratio = if max_chars > 0 {
            common_chars as f32 / max_chars as f32
        } else {
            0.0
        };
        if ratio < 0.18 {
            return (Vec::new(), Vec::new(), ratio);
        }
        let old_ranges = if let (Some(first), Some(last)) = (old_mid.first(), old_mid.last()) {
            vec![(first.1, last.2)]
        } else {
            Vec::new()
        };
        let new_ranges = if let (Some(first), Some(last)) = (new_mid.first(), new_mid.last()) {
            vec![(first.1, last.2)]
        } else {
            Vec::new()
        };
        return (old_ranges, new_ranges, ratio);
    }

    let m = old_mid.len();
    let n = new_mid.len();
    let stride = n + 1;
    let mut dp = vec![0u16; (m + 1) * stride];

    for i in (0..m).rev() {
        let row = i * stride;
        let next_row = (i + 1) * stride;
        for j in (0..n).rev() {
            if old_mid[i].0 == new_mid[j].0 {
                dp[row + j] = dp[next_row + j + 1].saturating_add(1);
            } else {
                let down = dp[next_row + j];
                let right = dp[row + j + 1];
                dp[row + j] = down.max(right);
            }
        }
    }

    let mut old_changed = Vec::new();
    let mut new_changed = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < m && j < n {
        if old_mid[i].0 == new_mid[j].0 {
            common_chars += old_mid[i].0.len();
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
            old_changed.push((old_mid[i].1, old_mid[i].2));
            i += 1;
        } else {
            new_changed.push((new_mid[j].1, new_mid[j].2));
            j += 1;
        }
    }
    while i < m {
        old_changed.push((old_mid[i].1, old_mid[i].2));
        i += 1;
    }
    while j < n {
        new_changed.push((new_mid[j].1, new_mid[j].2));
        j += 1;
    }

    let ratio = if max_chars > 0 {
        common_chars as f32 / max_chars as f32
    } else {
        0.0
    };
    if ratio < 0.18 {
        return (Vec::new(), Vec::new(), ratio);
    }

    (
        merge_byte_ranges(old_changed),
        merge_byte_ranges(new_changed),
        ratio,
    )
}

fn compute_inline_diff_masks(lines: &[DiffLine]) -> Vec<Vec<(usize, usize)>> {
    let mut masks = vec![Vec::new(); lines.len()];
    let mut idx = 0usize;

    while idx < lines.len() {
        if lines[idx].kind != DiffLineKind::Removed {
            idx += 1;
            continue;
        }

        let del_start = idx;
        while idx < lines.len() && lines[idx].kind == DiffLineKind::Removed {
            idx += 1;
        }
        let del_end = idx;

        let add_start = idx;
        while idx < lines.len() && lines[idx].kind == DiffLineKind::Added {
            idx += 1;
        }
        let add_end = idx;

        let del_count = del_end - del_start;
        let add_count = add_end - add_start;
        if add_count == 0 {
            continue;
        }

        if del_count * add_count <= 256 {
            struct InlinePairCandidate {
                score: f32,
                di: usize,
                ai: usize,
                old_ranges: Vec<(usize, usize)>,
                new_ranges: Vec<(usize, usize)>,
            }

            let mut candidates: Vec<InlinePairCandidate> = Vec::new();
            for di in 0..del_count {
                let old_body = diff_line_code_body(&lines[del_start + di]);
                for ai in 0..add_count {
                    let new_body = diff_line_code_body(&lines[add_start + ai]);
                    let (old_ranges, new_ranges, score) =
                        compute_inline_pair_ranges(old_body, new_body);
                    if score >= 0.18 && (!old_ranges.is_empty() || !new_ranges.is_empty()) {
                        candidates.push(InlinePairCandidate {
                            score,
                            di,
                            ai,
                            old_ranges,
                            new_ranges,
                        });
                    }
                }
            }
            candidates.sort_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then_with(|| a.di.cmp(&b.di))
                    .then_with(|| a.di.abs_diff(a.ai).cmp(&b.di.abs_diff(b.ai)))
                    .then_with(|| a.ai.cmp(&b.ai))
            });

            let mut used_del = vec![false; del_count];
            let mut used_add = vec![false; add_count];
            for cand in candidates {
                if used_del[cand.di] || used_add[cand.ai] {
                    continue;
                }
                used_del[cand.di] = true;
                used_add[cand.ai] = true;
                masks[del_start + cand.di] = cand.old_ranges;
                masks[add_start + cand.ai] = cand.new_ranges;
            }
        } else {
            let pair_count = del_count.min(add_count);
            for k in 0..pair_count {
                let old_body = diff_line_code_body(&lines[del_start + k]);
                let new_body = diff_line_code_body(&lines[add_start + k]);
                let (old_ranges, new_ranges, score) =
                    compute_inline_pair_ranges(old_body, new_body);
                if score >= 0.18 {
                    masks[del_start + k] = old_ranges;
                    masks[add_start + k] = new_ranges;
                }
            }
        }
    }

    masks
}

fn diff_code_span_text(slice: &str, color: Color) -> Element {
    Element::text(
        slice,
        TextStyle {
            font: FontKind::Mono,
            size: 11.5,
            weight: FontWeight::Regular,
            line_height: 1.25,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    )
    .with_style(LayoutStyle::default().shrink(0.0))
}

fn build_highlighted_code_cell(
    code_body: &str,
    dark: bool,
    highlight_ranges: &[(usize, usize)],
    highlight_bg: Option<Color>,
) -> Element {
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .padding(Edges::new(0.0, 12.0, 0.0, 4.0))
            .gap(0.0)
            .align(Align::Center)
            .clip(),
    );

    if code_body.is_empty() {
        let base_color = syntax_palette(dark).base;
        return row.child(diff_code_span_text(" ", base_color));
    }

    let spans = tokenize_code_spans(code_body, dark);
    let Some(hl_bg) = highlight_bg.filter(|_| !highlight_ranges.is_empty()) else {
        for (text, color) in spans {
            row = row.child(diff_code_span_text(&text, color));
        }
        return row;
    };

    let mut ranged_spans: Vec<(usize, usize, Color)> = Vec::with_capacity(spans.len());
    let mut offset = 0usize;
    for (text, color) in &spans {
        let next = offset + text.len();
        ranged_spans.push((offset, next, *color));
        offset = next;
    }

    let mut segments: Vec<(usize, usize, bool)> = Vec::new();
    let mut cursor = 0usize;
    let total_len = code_body.len();
    for &(raw_start, raw_end) in highlight_ranges {
        let start = raw_start.min(total_len);
        let end = raw_end.min(total_len);
        if start >= end {
            continue;
        }
        if start > cursor {
            segments.push((cursor, start, false));
        }
        segments.push((start, end, true));
        cursor = end;
    }
    if cursor < total_len {
        segments.push((cursor, total_len, false));
    }

    for (seg_start, seg_end, is_highlighted) in segments {
        if is_highlighted {
            let mut hl_row = Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(0.0).align(Align::Center).shrink(0.0))
                .with_background(hl_bg)
                .with_radius(2.0);
            for &(s_start, s_end, color) in &ranged_spans {
                if s_end <= seg_start || s_start >= seg_end {
                    continue;
                }
                let ov_start = s_start.max(seg_start);
                let ov_end = s_end.min(seg_end);
                if ov_start < ov_end {
                    hl_row = hl_row.child(diff_code_span_text(&code_body[ov_start..ov_end], color));
                }
            }
            row = row.child(hl_row);
        } else {
            for &(s_start, s_end, color) in &ranged_spans {
                if s_end <= seg_start || s_start >= seg_end {
                    continue;
                }
                let ov_start = s_start.max(seg_start);
                let ov_end = s_end.min(seg_end);
                if ov_start < ov_end {
                    row = row.child(diff_code_span_text(&code_body[ov_start..ov_end], color));
                }
            }
        }
    }

    row
}

fn diff_gutter_cell(
    num: Option<u32>,
    color: Color,
    bg: Color,
    right_border: Option<Color>,
) -> Element {
    let text = num.map(|n| n.to_string()).unwrap_or_default();
    let inner_w = if right_border.is_some() { 37.0 } else { 38.0 };
    let num_text = Element::text(
        text,
        TextStyle {
            font: FontKind::Mono,
            size: 11.0,
            weight: FontWeight::Regular,
            line_height: 1.25,
            color,
            align: TextAlign::Right,
            wrap: false,
        },
    )
    .with_style(
        LayoutStyle::default()
            .w(inner_w)
            .padding(Edges::new(0.0, 7.0, 0.0, 4.0))
            .shrink(0.0),
    );

    let mut cell = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(38.0)
                .h_full()
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(num_text);

    if let Some(border_color) = right_border {
        cell = cell.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(1.0).h_full().shrink(0.0))
                .with_background(border_color),
        );
    }
    if bg.a > 0.0 {
        cell = cell.with_background(bg);
    }
    cell
}

fn split_hunk_header_text(raw: &str) -> (&str, Option<&str>) {
    if let Some(rest) = raw.strip_prefix("@@") {
        if let Some(end) = rest.find("@@") {
            let split_at = 2 + end + 2;
            let range_part = &raw[..split_at];
            let ctx_part = &raw[split_at..];
            if ctx_part.trim().is_empty() {
                return (range_part, None);
            }
            return (range_part, Some(ctx_part));
        }
    }
    (raw, None)
}

fn build_compact_diff_view(unified_diff: &str, tokens: &ResolvedTokens) -> Element {
    let lines = parse_unified_diff(unified_diff);
    let inline_masks = compute_inline_diff_masks(&lines);
    let is_dark = tokens.theme == ThemeMode::Dark;

    let surface_bg = if is_dark {
        Color::from_rgba8(0x14, 0x15, 0x19, 0xff)
    } else {
        Color::from_rgba8(0xff, 0xff, 0xff, 0xff)
    };
    let ln_border = if is_dark {
        Color::rgba(1.0, 1.0, 1.0, 0.05)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.06)
    };
    let ctx_ln_color = if is_dark {
        Color::from_rgba8(0x82, 0x8b, 0x99, 0xff)
    } else {
        Color::from_rgba8(0x65, 0x6d, 0x76, 0xff)
    };

    let add_bg = if is_dark {
        Color::rgba(46.0 / 255.0, 160.0 / 255.0, 67.0 / 255.0, 0.16)
    } else {
        Color::from_rgba8(0xe6, 0xff, 0xec, 0xff)
    };
    let add_gutter_bg = if is_dark {
        Color::rgba(46.0 / 255.0, 160.0 / 255.0, 67.0 / 255.0, 0.22)
    } else {
        Color::from_rgba8(0xcc, 0xff, 0xd8, 0xff)
    };
    let add_ln_color = if is_dark {
        Color::from_rgba8(0x68, 0xc9, 0x7a, 0xff)
    } else {
        Color::from_rgba8(0x1a, 0x7f, 0x37, 0xff)
    };
    let add_sign_color = if is_dark {
        Color::from_rgba8(0x3f, 0xb9, 0x50, 0xff)
    } else {
        Color::from_rgba8(0x1a, 0x7f, 0x37, 0xff)
    };
    let add_word_bg = if is_dark {
        Color::from_rgba8(63, 185, 80, 92)
    } else {
        Color::from_rgba8(171, 242, 188, 255)
    };

    let del_bg = if is_dark {
        Color::rgba(248.0 / 255.0, 81.0 / 255.0, 73.0 / 255.0, 0.16)
    } else {
        Color::from_rgba8(0xff, 0xeb, 0xe9, 0xff)
    };
    let del_gutter_bg = if is_dark {
        Color::rgba(248.0 / 255.0, 81.0 / 255.0, 73.0 / 255.0, 0.22)
    } else {
        Color::from_rgba8(0xff, 0xd7, 0xd5, 0xff)
    };
    let del_ln_color = if is_dark {
        Color::from_rgba8(0xe6, 0x7c, 0x76, 0xff)
    } else {
        Color::from_rgba8(0xcf, 0x22, 0x2e, 0xff)
    };
    let del_sign_color = if is_dark {
        Color::from_rgba8(0xf8, 0x51, 0x49, 0xff)
    } else {
        Color::from_rgba8(0xcf, 0x22, 0x2e, 0xff)
    };
    let del_word_bg = if is_dark {
        Color::from_rgba8(248, 81, 73, 97)
    } else {
        Color::from_rgba8(255, 129, 130, 102)
    };

    let hunk_bg = if is_dark {
        Color::rgba(56.0 / 255.0, 139.0 / 255.0, 253.0 / 255.0, 0.11)
    } else {
        Color::from_rgba8(0xdd, 0xf4, 0xff, 0xff)
    };
    let hunk_gutter_bg = if is_dark {
        Color::rgba(56.0 / 255.0, 139.0 / 255.0, 253.0 / 255.0, 0.18)
    } else {
        Color::from_rgba8(0xb6, 0xe3, 0xff, 0xff)
    };
    let hunk_fg = if is_dark {
        Color::from_rgba8(0x79, 0xb8, 0xff, 0xff)
    } else {
        Color::from_rgba8(0x09, 0x69, 0xda, 0xff)
    };

    let mut container = Element::column(Role::CodeBlock)
        .with_label("diff")
        .with_style(LayoutStyle::column().w_full().clip())
        .with_background(surface_bg);

    for (line_idx, line) in lines.iter().enumerate() {
        let row = match line.kind {
            DiffLineKind::FileHeader => Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .h(22.0)
                        .px(10.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .child(Element::text(
                    line.text.clone(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.25,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )),
            DiffLineKind::Hunk => {
                let (range_part, ctx_part) = split_hunk_header_text(&line.text);
                let mut hunk_code = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .grow(1.0)
                            .min_w(0.0)
                            .h_full()
                            .padding(Edges::new(0.0, 12.0, 0.0, 4.0))
                            .gap(0.0)
                            .align(Align::Center)
                            .clip(),
                    )
                    .child(
                        Element::text(
                            range_part,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 11.0,
                                weight: FontWeight::Regular,
                                line_height: 1.25,
                                color: hunk_fg,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .with_style(LayoutStyle::default().shrink(0.0)),
                    );
                if let Some(ctx) = ctx_part {
                    hunk_code = hunk_code.child(
                        Element::text(
                            ctx,
                            TextStyle {
                                font: FontKind::Mono,
                                size: 11.0,
                                weight: FontWeight::Regular,
                                line_height: 1.25,
                                color: hunk_fg.with_alpha(0.78),
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .with_style(LayoutStyle::default().shrink(0.0)),
                    );
                }
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .h(22.0)
                            .align(Align::Center)
                            .clip(),
                    )
                    .with_background(hunk_bg)
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w(76.0)
                                    .h_full()
                                    .align(Align::Center)
                                    .justify(Justify::Center)
                                    .shrink(0.0),
                            )
                            .with_background(hunk_gutter_bg)
                            .child(Element::text(
                                "···",
                                TextStyle {
                                    font: FontKind::Mono,
                                    size: 11.0,
                                    weight: FontWeight::Regular,
                                    line_height: 1.2,
                                    color: hunk_fg,
                                    align: TextAlign::Center,
                                    wrap: false,
                                },
                            )),
                    )
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(18.0).h_full().shrink(0.0)),
                    )
                    .child(hunk_code)
            }
            DiffLineKind::Added | DiffLineKind::Removed | DiffLineKind::Context => {
                let (gutter_bg, row_bg, sign_char, sign_color, num_color, word_bg) = match line.kind
                {
                    DiffLineKind::Added => (
                        add_gutter_bg,
                        add_bg,
                        "+",
                        add_sign_color,
                        add_ln_color,
                        Some(add_word_bg),
                    ),
                    DiffLineKind::Removed => (
                        del_gutter_bg,
                        del_bg,
                        "−",
                        del_sign_color,
                        del_ln_color,
                        Some(del_word_bg),
                    ),
                    _ => (
                        Color::TRANSPARENT,
                        Color::TRANSPARENT,
                        " ",
                        Color::TRANSPARENT,
                        ctx_ln_color,
                        None,
                    ),
                };

                let code_body = diff_line_code_body(line);
                let old_gutter =
                    diff_gutter_cell(line.old_line, num_color, gutter_bg, Some(ln_border));
                let new_gutter = diff_gutter_cell(line.new_line, num_color, gutter_bg, None);
                let sign_cell = Element::text(
                    sign_char,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::SemiBold,
                        line_height: 1.25,
                        color: sign_color,
                        align: TextAlign::Center,
                        wrap: false,
                    },
                )
                .with_style(LayoutStyle::default().w(18.0).shrink(0.0));

                let code_cell = build_highlighted_code_cell(
                    code_body,
                    is_dark,
                    &inline_masks[line_idx],
                    word_bg,
                );

                let mut row_el = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .h(18.0)
                            .align(Align::Center)
                            .clip(),
                    )
                    .child(old_gutter)
                    .child(new_gutter)
                    .child(sign_cell)
                    .child(code_cell);

                if row_bg.a > 0.0 {
                    row_el = row_el.with_background(row_bg);
                }

                row_el
            }
        };
        container = container.child(row);
    }

    container
}

fn build_impact_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();
    let live_diff = task
        .and_then(|t| state.task_diffs.get(&t.id))
        .filter(|d| d.available);
    let branch_name = live_diff
        .and_then(|d| d.branch.as_deref())
        .filter(|b| !b.is_empty())
        .or_else(|| task.and_then(|t| t.branch.as_deref()).filter(|b| !b.is_empty()))
        .unwrap_or(if is_demo {
            "roger/discount-codes-126e37"
        } else {
            "main"
        });
    let zoom = state.impact_zoom_pct;
    let zoom_scale = (f32::from(zoom) / 105.0).clamp(0.65, 1.45);
    let is_light = state.theme == ThemeMode::Light || tokens.theme == ThemeMode::Light;

    let impact_pill = Element::row(Role::Badge)
        .with_label("Change Impact")
        .with_style(
            LayoutStyle::row()
                .px(9.0)
                .py(3.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(tokens.spark.with_alpha(0.14))
        .with_border(Border::new(1.0, tokens.spark.with_alpha(0.5)))
        .with_radius(6.0)
        .child(label(
            "Change Impact",
            11.0,
            FontWeight::SemiBold,
            tokens.spark,
        ));

    let fit_hovered = hovered_test_id == Some("inspector-impact-fit");
    let fit_focused = focused_test_id == Some("inspector-impact-fit");
    let fit_btn = Element::row(Role::Button)
        .with_test_id("inspector-impact-fit")
        .with_label("Fit Impact")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if fit_hovered {
            tokens.bg_surface_hover
        } else if zoom == 105 {
            tokens.bg_surface_active
        } else {
            tokens.bg_chat
        })
        .with_border(if fit_focused {
            Border::new(1.5, tokens.focus_ring)
        } else {
            Border::new(1.0, tokens.border_subtle)
        })
        .with_radius(6.0)
        .with_action(UiAction::SetImpactZoom(105))
        .with_focusable(true)
        .with_focused(fit_focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(IconKind::Orbit, tokens.text_secondary, 11.5))
        .child(label(
            "Fit Impact",
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let open_diff_hovered = hovered_test_id == Some("inspector-impact-open-diff");
    let open_diff_btn = Element::row(Role::Button)
        .with_test_id("inspector-impact-open-diff")
        .with_label("Open Diff")
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .px(9.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if open_diff_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_chat
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .with_action(UiAction::SelectInspectorTab(InspectorTab::Diff))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            IconKind::GitCompare,
            tokens.text_secondary,
            11.5,
        ))
        .child(label(
            "Open Diff",
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    if !is_demo {
        let repo_index =
            state.repo_index_for_project(task.and_then(|t| t.project_id.as_deref()));
        let total_add: usize = live_diff
            .map(|d| d.files.iter().map(|f| f.additions).sum())
            .unwrap_or(0);
        let total_del: usize = live_diff
            .map(|d| d.files.iter().map(|f| f.deletions).sum())
            .unwrap_or(0);
        let diff_file_count = live_diff.map_or(0, |d| d.files.len());

        let Some(repo_idx) = repo_index.filter(|r| !r.domains.is_empty()) else {
            let empty_banner = Element::row(Role::Region)
                .with_test_id("inspector-impact-card")
                .with_label("Change Impact")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .h(44.0)
                        .px(12.0)
                        .gap(9.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface.with_alpha(0.75))
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(8.0)
                .child(impact_pill)
                .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
                .child(Element::text(
                    branch_name,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::Medium,
                        line_height: 1.3,
                        color: tokens.text_strong,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(label(
                    "Repository not indexed yet",
                    11.5,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(spacer())
                .child(open_diff_btn);

            let empty_body = Element::column(Role::Region)
                .with_test_id("inspector-impact-empty")
                .with_label("Repository not indexed yet")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .max_w(520.0)
                        .padding(Edges::all(24.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(10.0)
                .child(Element::icon(IconKind::Share, tokens.text_muted, 18.0))
                .child(label(
                    "Repository not indexed yet",
                    13.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(paragraph(
                    "Index this repository in Roger to visualize codebase domains and change impact.",
                    12.0,
                    tokens.text_muted,
                    1.4,
                ));

            let empty_canvas = Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(empty_body);

            return Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .gap(10.0),
                )
                .child(empty_banner)
                .child(empty_canvas);
        };

        let domains = &repo_idx.domains;
        let visible_domains = domains.len().min(8);
        let mut live_banner = Element::row(Role::Region)
            .with_test_id("inspector-impact-card")
            .with_label("Change Impact")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(44.0)
                    .px(12.0)
                    .gap(9.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface.with_alpha(0.75))
            .with_border(Border::new(1.0, tokens.spark.with_alpha(0.42)))
            .with_radius(8.0)
            .child(impact_pill)
            .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
            .child(Element::text(
                branch_name,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(label(
                format!(
                    "{} domains · {} files",
                    domains.len(),
                    if diff_file_count > 0 {
                        diff_file_count
                    } else {
                        repo_idx.total_files
                    }
                ),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));

        if live_diff.is_some() {
            live_banner = live_banner
                .child(Element::text(
                    format!("+{total_add}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: tokens.success,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(Element::text(
                    format!("-{total_del}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
        }
        live_banner = live_banner.child(spacer()).child(fit_btn).child(open_diff_btn);

        let mut graph_stage = Element::container(Role::Canvas)
            .with_label("Domain impact graph")
            .with_style(LayoutStyle::default().w(580.0).h(340.0).shrink(0.0));

        let palette = [
            tokens.spark,
            tokens.accent_text,
            tokens.merged,
            tokens.success,
            tokens.warning,
        ];
        for (i, d) in domains.iter().take(visible_domains).enumerate() {
            let angle = (i as f32 / visible_domains.max(1) as f32) * std::f32::consts::TAU
                - std::f32::consts::FRAC_PI_2;
            let rx = 185.0 * zoom_scale.min(1.15);
            let ry = 108.0 * zoom_scale.min(1.15);
            let left = (290.0 + angle.cos() * rx - 56.0).clamp(6.0, 462.0);
            let top = (145.0 + angle.sin() * ry - 32.0).clamp(6.0, 236.0);
            let layer_tag = if d.layer.trim().is_empty() {
                "DOMAIN".to_string()
            } else {
                d.layer.trim().to_ascii_uppercase()
            };
            let files_tag = format!("{}f", d.file_count);
            let touched = live_diff.is_some_and(|diff| {
                diff.files.iter().any(|f| {
                    let p_lower = f.path.to_ascii_lowercase();
                    d.globs.iter().any(|g| {
                        let prefix = g.trim_end_matches('*').trim_end_matches('/');
                        !prefix.is_empty() && p_lower.contains(&prefix.to_ascii_lowercase())
                    }) || (!d.label.is_empty() && p_lower.contains(&d.label.to_ascii_lowercase()))
                })
            });
            let ring_color = if touched {
                tokens.spark
            } else {
                palette[i % palette.len()]
            };
            graph_stage = graph_stage.child(impact_domain_node(
                top,
                left,
                &layer_tag,
                &files_tag,
                &d.label,
                None,
                touched,
                is_light,
                zoom_scale,
                ring_color,
                tokens,
            ));
        }

        let live_canvas = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .clip(),
            )
            .child(graph_stage);

        return Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .gap(10.0),
            )
            .child(live_banner)
            .child(live_canvas);
    }

    let banner = Element::row(Role::Region)
        .with_test_id("inspector-impact-card")
        .with_label("Change Impact")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .px(12.0)
                .gap(9.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.75))
        .with_border(Border::new(1.0, tokens.spark.with_alpha(0.42)))
        .with_radius(8.0)
        .child(impact_pill)
        .child(Element::icon(IconKind::GitBranch, tokens.text_muted, 12.0))
        .child(Element::text(
            branch_name,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Medium,
                line_height: 1.3,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(label(
            "2 of 4 domains · 2 files ·",
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
        .child(Element::text(
            "+33",
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.success,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(Element::text(
            "-7",
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::SemiBold,
                line_height: 1.3,
                color: tokens.danger,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(spacer())
        .child(fit_btn)
        .child(open_diff_btn);

    let mut graph_stage = Element::container(Role::Canvas)
        .with_label("Domain impact graph")
        .with_style(
            LayoutStyle::default()
                .w(540.0)
                .h(320.0)
                .shrink(0.0),
        );

    let scale_pos = |top: f32, left: f32| -> (f32, f32) {
        let cy = 160.0;
        let cx = 270.0;
        let scaled_top = cy + (top - cy) * zoom_scale;
        let scaled_left = cx + (left - cx) * zoom_scale;
        (scaled_top, scaled_left)
    };

    let (core_t, core_l) = scale_pos(20.0, 200.0);
    let (tools_t, tools_l) = scale_pos(138.0, 96.0);
    let (data_t, data_l) = scale_pos(116.0, 344.0);
    let (infra_t, infra_l) = scale_pos(204.0, 230.0);

    let hi_circle = (64.0 * zoom_scale).clamp(40.0, 88.0);
    let hi_radius = hi_circle * 0.5;
    let core_cx = core_l + 56.0;
    let core_cy = core_t + hi_radius;
    let tools_cx = tools_l + 56.0;
    let tools_cy = tools_t + hi_radius;

    let p0_x = tools_cx + hi_radius * 0.72;
    let p0_y = tools_cy - hi_radius * 0.69;
    let p2_x = core_cx - hi_radius * 0.72;
    let p2_y = core_cy + hi_radius * 0.69;
    let p1_x = (p0_x + p2_x) * 0.5 + 15.0 * zoom_scale;
    let p1_y = (p0_y + p2_y) * 0.5 + 13.0 * zoom_scale;

    let glow_steps = 28usize;
    let glow_size = 7.0;
    for i in 0..=glow_steps {
        let t = i as f32 / glow_steps as f32;
        let inv = 1.0 - t;
        let x = inv * inv * p0_x + 2.0 * inv * t * p1_x + t * t * p2_x;
        let y = inv * inv * p0_y + 2.0 * inv * t * p1_y + t * t * p2_y;
        graph_stage = graph_stage.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::tl(
                            y - glow_size * 0.5,
                            x - glow_size * 0.5,
                        ))
                        .w(glow_size)
                        .h(glow_size),
                )
                .with_background(tokens.spark.with_alpha(0.11))
                .with_radius(glow_size * 0.5),
        );
    }

    let arc_steps = 48usize;
    let dot_size = 2.5;
    for i in 0..=arc_steps {
        let t = i as f32 / arc_steps as f32;
        let inv = 1.0 - t;
        let x = inv * inv * p0_x + 2.0 * inv * t * p1_x + t * t * p2_x;
        let y = inv * inv * p0_y + 2.0 * inv * t * p1_y + t * t * p2_y;
        graph_stage = graph_stage.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::tl(
                            y - dot_size * 0.5,
                            x - dot_size * 0.5,
                        ))
                        .w(dot_size)
                        .h(dot_size),
                )
                .with_background(tokens.spark.with_alpha(0.95))
                .with_radius(dot_size * 0.5),
        );
    }

    graph_stage = graph_stage
        .child(impact_domain_node(
            core_t,
            core_l,
            "CORE",
            "1f",
            "Core Source",
            Some(("+11", "-3")),
            true,
            is_light,
            zoom_scale,
            tokens.spark,
            tokens,
        ))
        .child(impact_domain_node(
            tools_t,
            tools_l,
            "TOOLS",
            "1f",
            "Test Suite",
            Some(("+22", "-4")),
            true,
            is_light,
            zoom_scale,
            tokens.spark,
            tokens,
        ))
        .child(impact_domain_node(
            data_t,
            data_l,
            "DATA",
            "1f",
            "Data",
            None,
            false,
            is_light,
            zoom_scale,
            tokens.merged,
            tokens,
        ))
        .child(impact_domain_node(
            infra_t,
            infra_l,
            "INFRA",
            "4f",
            "Root Config",
            None,
            false,
            is_light,
            zoom_scale,
            tokens.success,
            tokens,
        ));

    let untouched_dot = if is_light {
        tokens.text_secondary
    } else {
        tokens.text_muted.with_alpha(0.7)
    };
    let legend_pill = Element::row(Role::Region)
        .with_label("Impact legend")
        .with_style(
            LayoutStyle::row()
                .px(12.0)
                .py(5.0)
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.85))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(legend_item("Added", tokens.success, tokens))
        .child(legend_item("Modified", tokens.spark, tokens))
        .child(legend_item("Deleted", tokens.danger, tokens))
        .child(legend_item("Untouched", untouched_dot, tokens));

    let zoom_out_target = (i32::from(zoom) - 15).clamp(50, 200);
    let zoom_in_target = (i32::from(zoom) + 15).clamp(50, 200);

    let zoom_out_btn = zoom_bar_button(
        "inspector-impact-zoom-out",
        "-",
        None,
        "Zoom out",
        UiAction::SetImpactZoom(zoom_out_target),
        hovered_test_id == Some("inspector-impact-zoom-out"),
        focused_test_id == Some("inspector-impact-zoom-out"),
        tokens,
    );
    let zoom_in_btn = zoom_bar_button(
        "inspector-impact-zoom-in",
        "+",
        None,
        "Zoom in",
        UiAction::SetImpactZoom(zoom_in_target),
        hovered_test_id == Some("inspector-impact-zoom-in"),
        focused_test_id == Some("inspector-impact-zoom-in"),
        tokens,
    );
    let zoom_fit_btn = zoom_bar_button(
        "inspector-impact-zoom-fit",
        "Fit",
        Some(IconKind::Grid),
        "Reset zoom to fit",
        UiAction::SetImpactZoom(105),
        hovered_test_id == Some("inspector-impact-zoom-fit"),
        focused_test_id == Some("inspector-impact-zoom-fit"),
        tokens,
    );
    let zoom_impact_btn = zoom_bar_button(
        "inspector-impact-zoom-reset",
        "Impact",
        Some(IconKind::CircleDot),
        "Center impact graph",
        UiAction::SetImpactZoom(105),
        hovered_test_id == Some("inspector-impact-zoom-reset"),
        focused_test_id == Some("inspector-impact-zoom-reset"),
        tokens,
    );

    let zoom_pill = Element::row(Role::Region)
        .with_label("Graph controls")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.9))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(999.0)
        .child(zoom_out_btn)
        .child(
            Element::text(
                format!("{zoom}%"),
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::Medium,
                    line_height: 1.2,
                    color: tokens.text_primary,
                    align: TextAlign::Center,
                    wrap: false,
                },
            )
            .with_test_id("inspector-impact-zoom-value"),
        )
        .child(zoom_in_btn)
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).h(12.0).shrink(0.0))
                .with_background(tokens.border_medium),
        )
        .child(zoom_fit_btn)
        .child(
            Element::container(Role::Separator)
                .with_style(LayoutStyle::default().w(1.0).h(12.0).shrink(0.0))
                .with_background(tokens.border_medium),
        )
        .child(zoom_impact_btn);

    let bottom_left_controls = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(8.0, 2.0))
                .align(Align::Start)
                .gap(6.0),
        )
        .child(legend_pill)
        .child(zoom_pill);

    let canvas = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .child(
            Element::radial_glow(
                0.48,
                0.46,
                210.0,
                160.0,
                tokens.spark.with_alpha(0.055),
            )
            .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
        .child(graph_stage)
        .child(bottom_left_controls);

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .gap(10.0),
        )
        .child(banner)
        .child(canvas)
}

#[allow(clippy::too_many_arguments)]
fn zoom_bar_button(
    test_id: &str,
    text: &str,
    icon: Option<IconKind>,
    aria_label: &str,
    action: UiAction,
    hovered: bool,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let fg = if hovered {
        tokens.text_strong
    } else {
        tokens.text_secondary
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(aria_label)
        .with_style(
            LayoutStyle::row()
                .h(20.0)
                .px(6.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some(icon_kind) = icon {
        btn = btn.child(Element::icon(icon_kind, fg, 10.0));
    }
    btn = btn.child(label(text, 10.5, FontWeight::Medium, fg));
    if hovered {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    if focused {
        btn = btn.with_border(Border::new(1.0, tokens.focus_ring));
    }
    btn
}

#[allow(clippy::too_many_arguments)]
fn impact_domain_node(
    top: f32,
    left: f32,
    layer: &str,
    files_tag: &str,
    name: &str,
    delta: Option<(&str, &str)>,
    highlighted: bool,
    is_light: bool,
    zoom_scale: f32,
    ring_color: Color,
    tokens: &ResolvedTokens,
) -> Element {
    let base_size = if highlighted { 64.0 } else { 54.0 };
    let circle_size = (base_size * zoom_scale).clamp(40.0, 88.0);
    let circle_bg = if highlighted {
        ring_color.with_alpha(if is_light { 0.22 } else { 0.18 })
    } else if is_light {
        ring_color.with_alpha(0.14)
    } else {
        ring_color.with_alpha(0.07)
    };
    let circle_border = if highlighted {
        Border::new(2.0, ring_color)
    } else if is_light {
        Border::new(1.5, ring_color.with_alpha(0.75))
    } else {
        Border::new(1.0, ring_color.with_alpha(0.26))
    };
    let layer_fg = if highlighted || is_light {
        ring_color
    } else {
        ring_color.with_alpha(0.55)
    };
    let files_fg = if highlighted || is_light {
        tokens.text_strong
    } else {
        tokens.text_muted.with_alpha(0.72)
    };

    let mut circle = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w(circle_size)
                .h(circle_size)
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(1.0)
                .shrink(0.0),
        )
        .with_background(circle_bg)
        .with_border(circle_border)
        .with_radius(circle_size * 0.5)
        .child(label(layer, 9.0, FontWeight::Bold, layer_fg))
        .child(label(files_tag, 10.5, FontWeight::SemiBold, files_fg));

    if highlighted {
        circle = circle.with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 18.0,
            spread: 1.0,
            color: ring_color.with_alpha(if is_light { 0.25 } else { 0.34 }),
        });
    }

    let name_el = if highlighted {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .px(8.0)
                    .py(2.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(6.0)
            .child(label(name, 11.0, FontWeight::SemiBold, tokens.text_strong))
    } else if is_light {
        label(name, 11.0, FontWeight::SemiBold, tokens.text_primary)
    } else {
        label(
            name,
            11.0,
            FontWeight::Medium,
            tokens.text_muted.with_alpha(0.78),
        )
    };

    let mut node = Element::column(Role::Region)
        .with_label(format!("{name} {layer} {files_tag}"))
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tl(top, left))
                .w(112.0)
                .align(Align::Center)
                .gap(5.0),
        )
        .child(circle)
        .child(name_el);

    if let Some((ins, dels)) = delta {
        let delta_pill = Element::row(Role::Badge)
            .with_label(format!("{ins} {dels}"))
            .with_style(
                LayoutStyle::row()
                    .px(7.0)
                    .py(1.5)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_sidebar)
            .with_border(Border::new(1.0, ring_color.with_alpha(0.45)))
            .with_radius(999.0)
            .child(Element::text(
                ins,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.2,
                    color: tokens.success,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ))
            .child(Element::text(
                dels,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.2,
                    color: tokens.danger,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ));
        node = node.child(delta_pill);
    }

    node
}

fn legend_item(text: &str, dot_color: Color, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(dot_color)
                .with_radius(3.0),
        )
        .child(label(text, 10.5, FontWeight::Medium, tokens.text_muted))
}

fn build_review_guide_tab(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_demo = state.connection.is_demo();

    if !is_demo {
        let guide_artifact = task.and_then(|t| {
            state
                .artifacts_for_task(&t.id)
                .into_iter()
                .find(|a| {
                    a.kind == "review_guide"
                        || a.kind.to_ascii_lowercase().contains("review_guide")
                        || a.title.to_ascii_lowercase().contains("review guide")
                })
        });
        let branch = task
            .and_then(|t| t.branch.as_deref())
            .filter(|b| !b.is_empty())
            .unwrap_or("main");
        let base_branch = task
            .and_then(|t| t.base_branch.as_deref())
            .filter(|b| !b.is_empty())
            .unwrap_or("main");

        let mut container = Element::column(Role::Region)
            .with_test_id("inspector-review-guide-card")
            .with_label("Review guide")
            .with_style(LayoutStyle::column().w_full().max_w(780.0).gap(12.0));

        if let Some(art) = guide_artifact {
            let title = if art.title.trim().is_empty() {
                "Review Guide"
            } else {
                art.title.as_str()
            };
            container = container
                .child(label(title, 16.5, FontWeight::Bold, tokens.text_strong))
                .child(Element::text(
                    format!("{branch} ← {base_branch}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::Regular,
                        line_height: 1.35,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            if let Some(content) = art.content.as_deref().filter(|c| !c.trim().is_empty()) {
                container = container.child(
                    Element::column(Role::Region)
                        .with_style(LayoutStyle::column().w_full().padding(Edges::all(16.0)))
                        .with_background(tokens.bg_surface)
                        .with_border(Border::new(1.0, tokens.border_subtle))
                        .with_radius(10.0)
                        .child(render_artifact_markdown(content, tokens)),
                );
            } else {
                container = container.child(paragraph(
                    "Review guide artifact has no body content yet.",
                    12.5,
                    tokens.text_muted,
                    1.45,
                ));
            }
            return container;
        }

        let heading = task
            .map(|t| t.title.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Review Guide");
        return container
            .child(label(heading, 16.5, FontWeight::Bold, tokens.text_strong))
            .child(Element::text(
                format!("{branch} ← {base_branch}"),
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(
                Element::column(Role::Region)
                    .with_test_id("inspector-review-guide-empty")
                    .with_label("No review guide generated yet")
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::all(24.0))
                            .gap(8.0)
                            .align(Align::Center),
                    )
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(10.0)
                    .child(Element::icon(IconKind::ListChecks, tokens.text_muted, 18.0))
                    .child(label(
                        "No review guide generated yet",
                        13.0,
                        FontWeight::SemiBold,
                        tokens.text_strong,
                    ))
                    .child(paragraph(
                        "Once Roger generates a review guide artifact for this thread, it will appear here.",
                        12.0,
                        tokens.text_muted,
                        1.4,
                    )),
            );
    }

    let commit_title = task
        .map(|t| {
            if t.id == "otask_fruit_1" {
                "feat: add discount codes to the basket".to_string()
            } else {
                format!("feat: {}", t.title.to_lowercase())
            }
        })
        .unwrap_or_else(|| "feat: add discount codes to the basket".to_string());

    let branch = task
        .and_then(|t| t.branch.as_deref())
        .filter(|b| !b.is_empty())
        .unwrap_or("roger/discount-codes-126e37");
    let base_branch = task
        .and_then(|t| t.base_branch.as_deref())
        .filter(|b| !b.is_empty())
        .unwrap_or("main");

    let subtitle_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
        .child(Element::text(
            format!("{branch} ← {base_branch}"),
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
        .child(
            Element::row(Role::Badge)
                .with_label("Rules only")
                .with_style(
                    LayoutStyle::row()
                        .px(7.0)
                        .py(2.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(5.0)
                .child(label(
                    "Rules only",
                    10.5,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        )
        .child(label(
            "No review guide in this repo",
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));

    let summary_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
        .child(label("0", 17.0, FontWeight::Bold, tokens.text_strong))
        .child(label("of 4", 12.5, FontWeight::Regular, tokens.text_muted))
        .child(label(
            "changes need review",
            13.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let info_note = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(7.0))
        .child(Element::icon(IconKind::Refresh, tokens.text_muted, 11.5))
        .child(paragraph(
            "AI is still ranking. Changes caught by the built-in rules are already shown.",
            11.5,
            tokens.text_muted,
            1.4,
        ));

    let unranked_hovered = hovered_test_id == Some("inspector-guide-unranked");
    let unranked_focused = focused_test_id == Some("inspector-guide-unranked");
    let mut disclosure_1 = Element::row(Role::Button)
        .with_test_id("inspector-guide-unranked")
        .with_label("Not ranked yet · 2")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(8.0, 6.0, 6.0, 6.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleGuideUnranked)
        .with_focusable(true)
        .with_focused(unranked_focused)
        .with_selected(state.guide_unranked_open)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            if state.guide_unranked_open {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            tokens.text_muted,
            10.5,
        ))
        .child(label(
            "Not ranked yet · 2",
            12.0,
            FontWeight::Medium,
            if unranked_hovered || state.guide_unranked_open {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if unranked_hovered {
        disclosure_1 = disclosure_1.with_background(tokens.bg_surface_hover);
    }
    if unranked_focused {
        disclosure_1 = disclosure_1.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let skip_hovered = hovered_test_id == Some("inspector-guide-skip");
    let skip_focused = focused_test_id == Some("inspector-guide-skip");
    let mut disclosure_2 = Element::row(Role::Button)
        .with_test_id("inspector-guide-skip")
        .with_label("2 more changes you can skip")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(6.0, 6.0, 6.0, 6.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_radius(6.0)
        .with_action(UiAction::ToggleGuideSkip)
        .with_focusable(true)
        .with_focused(skip_focused)
        .with_selected(state.guide_skip_open)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            if state.guide_skip_open {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            tokens.text_muted,
            10.5,
        ))
        .child(label(
            "2 more changes you can skip",
            12.0,
            FontWeight::Medium,
            if skip_hovered || state.guide_skip_open {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if skip_hovered {
        disclosure_2 = disclosure_2.with_background(tokens.bg_surface_hover);
    }
    if skip_focused {
        disclosure_2 = disclosure_2.with_border(Border::new(1.5, tokens.focus_ring));
    }

    let is_fruit_1 = task.is_some_and(|t| t.id == "otask_fruit_1");
    let unranked_items = if is_fruit_1 {
        [
            ("src/cart.js", "Discount code normalization & totals update", "+11 -3"),
            ("tests/cart.test.js", "Discount code & free-delivery assertions", "+22 -4"),
        ]
    } else {
        [
            ("src/sprites.js", "Sprite screen-reader alt text helper", "+8 -2"),
            ("tests/sprites.test.js", "Accessibility role & alt checks", "+14 -1"),
        ]
    };
    let skip_items = if is_fruit_1 {
        [
            ("src/cart.js", "Export order & constant declaration spacing", "Low risk"),
            ("tests/cart.test.js", "Test import formatting", "Low risk"),
        ]
    } else {
        [
            ("src/catalog.js", "Formatting & comment cleanup", "Low risk"),
            ("package-lock.json", "No dependency graph changes", "Low risk"),
        ]
    };

    let checks = if is_fruit_1 {
        [
            (
                "PIXEL10 & FRUITY25 ignore case and whitespace",
                "src/cart.js · tests/cart.test.js",
            ),
            (
                "Free delivery threshold evaluated after discount",
                "src/cart.js · tests/cart.test.js",
            ),
        ]
    } else {
        [
            (
                "Unit test suite passes with zero regressions",
                "tests/cart.test.js · tests/sprites.test.js",
            ),
            (
                "Built-in static checks verified",
                "src/sprites.js · src/catalog.js",
            ),
        ]
    };

    let mut checks_card = Element::column(Role::Region)
        .with_label("Verified test checks")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .margin(Edges::new(10.0, 0.0, 0.0, 0.0))
                .padding(Edges::all(14.0))
                .gap(8.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.55))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(10.0)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
                .child(label(
                    "VERIFIED CHECKS",
                    10.0,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                ))
                .child(spacer())
                .child(badge("All checks passing", Tone::Success, tokens)),
        );

    for (title, files) in checks {
        let check_row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
            .child(Element::icon(IconKind::Check, tokens.success, 11.5))
            .child(label(title, 12.0, FontWeight::Medium, tokens.text_primary))
            .child(spacer())
            .child(Element::text(
                files,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Right,
                    wrap: false,
                },
            ));
        checks_card = checks_card.child(check_row);
    }

    let mut container = Element::column(Role::Region)
        .with_test_id("inspector-review-guide-card")
        .with_label("Review guide")
        .with_style(LayoutStyle::column().w_full().max_w(780.0).gap(10.0))
        .child(label(
            commit_title,
            16.5,
            FontWeight::Bold,
            tokens.text_strong,
        ))
        .child(subtitle_row)
        .child(summary_row)
        .child(info_note)
        .child(disclosure_1);

    if state.guide_unranked_open {
        container = container.child(build_guide_disclosure_items(
            "inspector-guide-unranked-list",
            &unranked_items,
            tokens,
        ));
    }

    container = container.child(disclosure_2);

    if state.guide_skip_open {
        container = container.child(build_guide_disclosure_items(
            "inspector-guide-skip-list",
            &skip_items,
            tokens,
        ));
    }

    container.child(checks_card)
}

fn build_guide_disclosure_items(
    test_id: &str,
    items: &[(&str, &str, &str)],
    tokens: &ResolvedTokens,
) -> Element {
    let mut list = Element::column(Role::List)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .margin(Edges::new(0.0, 0.0, 4.0, 18.0))
                .padding(Edges::xy(12.0, 10.0))
                .gap(8.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.6))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0);

    for (idx, (path, summary, tag)) in items.iter().enumerate() {
        if idx > 0 {
            list = list.child(divider(tokens));
        }
        let row = Element::row(Role::ListItem)
            .with_label(format!("{path} {summary}"))
            .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(10.0))
            .child(Element::text(
                *path,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: false,
                },
            ))
            .child(
                label(*summary, 11.5, FontWeight::Regular, tokens.text_secondary)
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            )
            .child(Element::text(
                *tag,
                TextStyle {
                    font: FontKind::Mono,
                    size: 10.5,
                    weight: FontWeight::Medium,
                    line_height: 1.25,
                    color: tokens.text_muted,
                    align: TextAlign::Right,
                    wrap: false,
                },
            ));
        list = list.child(row);
    }

    list
}

fn build_followup_bar(
    state: &AppState,
    task: Option<&OrchTask>,
    tokens: &ResolvedTokens,
    hovered_test_id: Option<&str>,
    focused_test_id: Option<&str>,
) -> Element {
    let is_active = task.is_some_and(|t| t.status.is_active());
    let placeholder_text = if is_active {
        "Queue a follow-up for when this turn finishes..."
    } else {
        "Steer or follow up on this thread..."
    };

    let input_focused = focused_test_id == Some("inspector-followup-pill")
        || state.active_input == TextInputTarget::Inspector;
    let input_text = state.inspector_input_text.as_str();
    let has_text = !input_text.trim().is_empty();

    let caret = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(2.0).h(16.0).shrink(0.0))
        .with_background(tokens.accent_color)
        .with_radius(1.0);

    let mut input_box = Element::row(Role::TextBox)
        .with_test_id("inspector-followup-pill")
        .accepts_files()
        .with_label(placeholder_text)
        .with_value(state.inspector_input_text.clone())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .h(30.0)
                .gap(2.0)
                .align(Align::Center),
        )
        .with_action(UiAction::FocusInput(TextInputTarget::Inspector))
        .with_focusable(true)
        .with_focused(input_focused)
        .with_cursor(CursorKind::Text);

    if input_text.is_empty() {
        if input_focused {
            input_box = input_box.child(caret);
        }
        input_box = input_box.child(Element::text(
            placeholder_text,
            TextStyle {
                font: FontKind::Sans,
                size: 13.5,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    } else {
        input_box = input_box.child(Element::text(
            input_text,
            TextStyle {
                font: FontKind::Sans,
                size: 13.5,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
        if input_focused {
            input_box = input_box.child(caret);
        }
    }

    let send_btn = send_button(
        "inspector-send",
        has_text,
        false,
        30.0,
        UiAction::SubmitActiveInput,
        hovered_test_id == Some("inspector-send"),
        tokens,
    );

    let pill_border = if input_focused {
        Border::new(1.5, tokens.focus_ring)
    } else {
        Border::new(1.0, tokens.border_medium)
    };

    let mut pill = Element::row(Role::Region)
        .with_label("Follow-up composer")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .max_w(680.0)
                .h(46.0)
                .padding(Edges::new(7.0, 8.0, 7.0, 12.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .with_border(pill_border)
        .with_radius(23.0)
        .with_action(UiAction::FocusInput(TextInputTarget::Inspector))
        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 14.0))
        .child(input_box);

    if is_active {
        if has_text {
            pill = pill.child(send_btn);
        }
        let stop_hovered = hovered_test_id == Some("inspector-stop");
        let stop_focused = focused_test_id == Some("inspector-stop");
        let stop_bg = if stop_hovered {
            Color::from_rgba8(0xec, 0x5d, 0x62, 0xff)
        } else {
            Color::from_rgba8(0xe5, 0x48, 0x4d, 0xff)
        };
        let stop_action = task
            .map(|t| UiAction::StopActiveThread(t.id.clone()))
            .unwrap_or(UiAction::NoOp);
        let mut stop_btn = Element::row(Role::Button)
            .with_test_id("inspector-stop")
            .with_label("Stop turn")
            .with_style(
                LayoutStyle::row()
                    .w(30.0)
                    .h(30.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .with_background(stop_bg)
            .with_radius(15.0)
            .with_action(stop_action)
            .with_focusable(true)
            .with_focused(stop_focused)
            .with_cursor(CursorKind::Pointer)
            .child(Element::icon(IconKind::Stop, Color::WHITE, 11.0));
        if stop_focused {
            stop_btn = stop_btn.with_border(Border::new(1.5, tokens.focus_ring));
        }
        pill = pill.child(stop_btn);
    } else {
        pill = pill.child(send_btn);
    }

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(6.0, 20.0, 14.0, 20.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(pill)
}

fn status_pill_badge(text: &str, tone: Tone, tokens: &ResolvedTokens) -> Element {
    let (bg, border, fg) = tone.colors(tokens);
    Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .px(8.0)
                .py(2.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0)
        .child(status_dot(tone, 6.0, tokens))
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg))
}

fn task_badge_for(task: &OrchTask) -> (&'static str, Tone) {
    if !task.blocked_by.is_empty() || task.work_stage == "blocked" {
        return ("Blocked", Tone::Warning);
    }
    task_status_badge(task.status)
}

fn task_ticket_key(task: &OrchTask) -> String {
    task.work_key
        .as_deref()
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("ROGER-{}", task.ticket_number))
}

fn split_file_path(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("root", path),
    }
}

fn normalize_summary_text(raw: &str) -> String {
    let lines: Vec<&str> = raw
        .lines()
        .map(|l| l.trim().trim_start_matches("- ").trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        raw.to_string()
    } else {
        lines.join(" ")
    }
}

fn task_status_badge(status: OrchTaskStatus) -> (&'static str, Tone) {
    match status {
        OrchTaskStatus::Queued
        | OrchTaskStatus::Running
        | OrchTaskStatus::Testing
        | OrchTaskStatus::Shipping => ("Building", Tone::Accent),
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => {
            ("Needs decision", Tone::Warning)
        }
        OrchTaskStatus::ReadyToShip => ("Ready to ship", Tone::Warning),
        OrchTaskStatus::Completed => ("Completed", Tone::Success),
        OrchTaskStatus::Paused => ("Paused", Tone::Muted),
        OrchTaskStatus::Failed => ("Failed", Tone::Danger),
        OrchTaskStatus::Cancelled => ("Cancelled", Tone::Muted),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let prefix: String = text.chars().take(max_chars).collect();
    format!("{prefix}...")
}
