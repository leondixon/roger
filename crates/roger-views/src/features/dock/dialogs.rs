use super::Dock;
use crate::features::routing_badge::{
    slot_chip, slot_chip_colors, task_classification_badge, work_type_color,
    work_type_menu_popover, BadgeSize,
};
use crate::features::shell::{dialog_modal, DialogSpec};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, DockAction, FontWeight, IconKind, InspectorTab, Role, SubmitKey, Transform,
    UiAction,
};
use roger_kit::{
    button, label, menu, mono_line, paragraph, popover, spacer, text_field, ButtonVariant,
    FieldProps, MenuItem,
};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{lookup_work_type, OrchTaskStatus, RoutingSlot, TaskCommand};
use roger_state::features::dock::{
    can_block, is_cancellable, DOCK_BLOCK_PICKER, DOCK_BLOCK_SEARCH, DOCK_FLAG_REASON, DOCK_MENU,
};
use roger_state::logic::threads::routing_feedback::{
    can_switch_thread_model, flag_save_preview, resolve_configured_tier_options, slot_description,
    task_routing_escalation_note, RoutingTierOption, ROUTING_REASON_PRESETS,
};
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::logic::threads::threads_hud::describe_task_loop_badge;

const FLAG_MODAL: &str = "dock-flag";
const MODEL_MENU: &str = "dock-flag-models";
const WORK_TYPE_MENU: &str = "dock-flag-work-types";
const REMOVE_MODAL: &str = "dock-remove";

fn context_menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    let id = ctx.state.features.dock.menu_task.as_ref()?;
    let task = ctx.state.task_by_id(id)?;
    let set = |value: &Option<String>| value.as_deref().is_some_and(|text| !text.is_empty());
    let item = |id: &str, name: &str, action: UiAction| MenuItem::new(id, name, action);
    let mut items = vec![
        item(
            "menu-flag",
            "Fix classification…",
            DockAction::FlagModel(task.id.clone()).into(),
        )
        .icon(IconKind::Flag)
        .icon_color(ctx.tokens.spark),
        item(
            "menu-activity",
            "Open activity",
            UiAction::OpenInspector {
                task_id: task.id.clone(),
                tab: InspectorTab::Activity,
            },
        )
        .icon(IconKind::Activity)
        .separator_before(),
    ];
    if !set(&task.merged_at)
        && !set(&task.acknowledged_at)
        && !matches!(
            task.status,
            OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
        )
    {
        let name = if ctx.state.is_turbo(&task.id) {
            "Disable Turbo mode"
        } else if ctx.state.is_autonomous(&task.id) {
            "Disable Autonomous mode"
        } else {
            "Enable Autonomous mode"
        };
        items.push(
            item(
                "menu-autonomy",
                name,
                UiAction::ToggleCardAutonomy(task.id.clone()),
            )
            .icon(IconKind::Bolt),
        );
    }
    if describe_task_loop_badge(task).is_some_and(|badge| badge.active) {
        let stopping = task
            .loop_state
            .as_ref()
            .is_some_and(|state| state.stop_after_current);
        let stop = |graceful| {
            DockAction::StopLoop {
                task_id: task.id.clone(),
                graceful,
            }
            .into()
        };
        items.push(
            item("menu-loop-after", "Stop loop after pass", stop(true))
                .icon(IconKind::Repeat)
                .disabled(stopping),
        );
        items.push(item("menu-loop-now", "Stop loop now", stop(false)).icon(IconKind::Stop));
    }
    items.push(
        item(
            "menu-attach",
            "Attach to launcher",
            DockAction::Attach(task.id.clone()).into(),
        )
        .icon(IconKind::Paperclip)
        .plain_hint("⇧Click"),
    );
    if can_block(task) {
        items.push(
            item(
                "menu-block",
                "Blocked by…",
                DockAction::PickBlockers(task.id.clone()).into(),
            )
            .icon(IconKind::Hourglass),
        );
    }
    let (end_id, name, icon, action) = if is_cancellable(task.status) {
        (
            "menu-cancel",
            "Cancel thread",
            IconKind::X,
            DockAction::Cancel(task.id.clone()),
        )
    } else {
        (
            "menu-remove",
            "Remove thread",
            IconKind::Trash2,
            DockAction::Remove(task.id.clone()),
        )
    };
    items.push(
        item(end_id, name, action.into())
            .icon(icon)
            .danger()
            .separator_before(),
    );
    menu(
        ctx.ui,
        DOCK_MENU,
        Placement {
            side: Side::Bottom,
            ..Default::default()
        },
        items,
        ctx.tokens,
    )
    .map(|menu| {
        let shown = ctx
            .ui
            .motion
            .value(&format!("popover:{DOCK_MENU}"), 0.0)
            .clamp(0.0, 1.0);
        menu.with_label(format!("Actions for {}", task.title))
            .with_effects(shown, 0.0, 0.0)
            .with_transform(Transform::new(0.0, 0.0, 0.98 + 0.02 * shown))
    })
}

fn check_row(
    ctx: &RenderCtx<'_>,
    id: String,
    title: &str,
    status: &str,
    checked: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let active = ctx.is_hovered(&id) || ctx.is_focused(&id);
    let mut row = Element::row(Role::CheckBox)
        .with_label(title)
        .with_checked(Some(checked))
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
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
    let mut box_el = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(14.0)
                .h(14.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(
            1.0,
            if checked {
                tokens.accent_color
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(3.0)
        .child(Element::icon(
            IconKind::Check,
            if checked {
                tokens.text_on_accent
            } else {
                roger_core::Color::TRANSPARENT
            },
            10.0,
        ));
    if checked {
        box_el = box_el.with_background(tokens.accent_color);
    }
    row.with_test_id(id)
        .with_tooltip(title)
        .child(box_el)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().grow(1.0).min_w(0.0).clip())
                .child(label(title, 11.0, FontWeight::Regular, tokens.text_primary).ellipsis()),
        )
        .child(
            label(status, 10.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().shrink(0.0)),
        )
}

fn block_picker(ctx: &RenderCtx<'_>) -> Option<Element> {
    let picker = ctx.state.features.dock.block_picker.as_ref()?;
    let tokens = ctx.tokens;
    popover(
        ctx.ui,
        DOCK_BLOCK_PICKER,
        Placement {
            side: Side::Bottom,
            ..Default::default()
        },
        tokens,
        || {
            let (total, choices) = ctx.state.blocker_choices(&picker.task_id);
            let search = text_field(
                ctx.ui,
                DOCK_BLOCK_SEARCH,
                FieldProps {
                    value: Some(ctx.state.field_text(DOCK_BLOCK_SEARCH)),
                    placeholder: "Search threads",
                    size: tokens.size_sm,
                    submit_key: SubmitKey::CmdEnter,
                    on_submit: (!picker.selected.is_empty()).then(|| DockAction::ConfirmBlock.into()),
                    ..Default::default()
                },
                tokens,
            )
            .with_label("Search threads");
            let mut list = roger_kit::scroll_area(ctx.ui, "dock-block-list", tokens)
                .with_role(Role::List)
                .with_label("Threads to wait for")
                .with_style(LayoutStyle::column().w_full().max_h(220.0).clip());
            if choices.is_empty() {
                list = list.child(paragraph(
                    if total == 0 {
                        "No other open threads."
                    } else {
                        "No threads match."
                    },
                    11.0,
                    tokens.text_muted,
                    1.4,
                ));
            }
            list = list.children(choices.into_iter().map(|task| {
                check_row(
                    ctx,
                    format!("block-pick-{}", task.id),
                    &task.title,
                    describe_thread_status(task).label,
                    picker.selected.contains(&task.id),
                    DockAction::ToggleBlocker(task.id.clone()).into(),
                )
            }));
            let busy = ctx.state.is_loading(TaskCommand::Block {
                task_id: picker.task_id.clone(),
                body: Default::default(),
            });
            let confirm = "dock-block-confirm";
            Element::column(Role::Dialog)
                .with_label("Threads to wait for")
                .with_style(LayoutStyle::column().w(300.0).p(8.0).gap(6.0))
                .child(boxed(ctx, DOCK_BLOCK_SEARCH, search))
                .child(list)
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().justify(Justify::End))
                        .child(
                            button(
                                confirm,
                                "Hold until done",
                                ButtonVariant::Primary,
                                None,
                                DockAction::ConfirmBlock.into(),
                                ctx.is_hovered(confirm),
                                ctx.is_focused(confirm),
                                tokens,
                            )
                            .with_disabled(busy || picker.selected.is_empty()),
                        ),
                )
        },
    )
}

fn boxed(ctx: &RenderCtx<'_>, id: &str, field: Element) -> Element {
    let tokens = ctx.tokens;
    let border = if ctx.is_focused(id) {
        tokens.accent_border
    } else {
        tokens.border_medium
    };
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_sm)
        .child(field)
}

fn chip(ctx: &RenderCtx<'_>, id: &str, name: &str, on: bool, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let fill = if on {
        tokens.accent_soft
    } else if ctx.is_hovered(id) || ctx.is_focused(id) {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_selected(on)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .clip(),
        )
        .with_background(fill)
        .with_border(Border::new(
            1.0,
            if on {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(999.0)
        .child(label(name, 10.5, FontWeight::Regular, tokens.text_primary).ellipsis())
}

fn flag_card(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let card = Element::column(Role::Dialog)
        .with_label("Fix classification")
        .with_style(LayoutStyle::column().w(472.0).max_w_full().p(18.0).gap(12.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0);
    let Some(flag) = &ctx.state.features.dock.flag else {
        return card;
    };
    let Some(task) = ctx.state.task_by_id(&flag.task_id) else {
        return card;
    };
    let settings = ctx.state.settings.clone().unwrap_or_default();
    let models = ctx.state.features.settings.models.as_ref();
    let actual = ctx.state.routing_tier_of(task);
    let used_badge = task_classification_badge(ctx, task, BadgeSize::Regular);
    let mut used_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(5.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0),
        )
        .child(
            label("Used:", 10.5, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    if let Some((badge, _, _)) = used_badge {
        used_row = used_row.child(badge);
    }
    if let Some(project) = task
        .project_id
        .as_ref()
        .and_then(|id| ctx.state.projects.iter().find(|p| p.id == *id))
    {
        used_row = used_row.child(
            label(
                format!("· {}", project.name),
                10.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    }
    let esc_note = task_routing_escalation_note(task);
    let goal = roger_state::logic::threads::status_ref_text::strip_status_refs(&task.goal);
    let prompt: String = if goal.trim().is_empty() {
        task.title.clone()
    } else {
        goal.trim().chars().take(220).collect()
    };
    let options = resolve_configured_tier_options(&settings, models);
    let chosen = (!flag.specific.is_empty())
        .then(|| {
            ctx.state
                .routing_model_choices()
                .into_iter()
                .find(|(value, _)| *value == flag.specific)
        })
        .flatten();
    let tier_model = options
        .iter()
        .find(|option| option.slot.as_str() == flag.tier)
        .map_or_else(|| flag.tier.clone(), |o| o.compact_model_label.clone());
    let target = chosen
        .as_ref()
        .map_or_else(|| tier_model.clone(), |(_, label)| label.clone());
    let selected_wt = flag.expected_work_type.as_deref();
    let selected_wt_entry = selected_wt
        .and_then(|slug| lookup_work_type(slug, &settings.work_type_index_overrides));
    let toggle_id = "dock-flag-specific";
    let build_tile = |option: &RoutingTierOption| {
        let current = actual == Some(option.slot);
        let usual = selected_wt_entry
            .as_ref()
            .is_some_and(|entry| entry.default_slot == option.slot);
        let selected = chosen.is_none() && flag.tier == option.slot.as_str();
        let id = format!("dock-flag-tier-{}", option.slot.as_str());
        let name = option.slot.label();
        let desc = slot_description(option.slot);
        let (slot_fg, slot_bg) = slot_chip_colors(option.slot, tokens);
        let mut title_row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(5.0).align(Align::Center))
            .child(slot_chip(option.slot, tokens, BadgeSize::Compact));
        if usual {
            title_row = title_row.child(label(
                "Usual",
                10.0,
                FontWeight::Medium,
                tokens.text_secondary,
            ));
        }
        if current {
            title_row = title_row.child(label("Used", 10.0, FontWeight::Regular, tokens.text_muted));
        }
        Element::column(Role::Button)
            .with_label(format!("{name}: {}", option.compact_model_label))
            .with_checked(Some(selected))
            .with_action(DockAction::FlagTier(option.slot.as_str().to_string()).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(desc)
            .with_style(LayoutStyle::column().w_full().p(8.0).gap(3.0).shrink(0.0))
            .with_background(if selected {
                slot_bg
            } else {
                tokens.bg_surface_hover
            })
            .with_border(Border::new(
                1.0,
                if selected {
                    slot_fg
                } else {
                    tokens.border_subtle
                },
            ))
            .with_radius(tokens.radius_md)
            .with_test_id(id)
            .child(title_row)
            .child(paragraph(desc, 10.0, tokens.text_muted, 1.3))
            .child(paragraph(
                option.compact_model_label.clone(),
                9.5,
                tokens.text_secondary,
                1.3,
            ))
    };
    let (allowed_options, other_options): (Vec<&RoutingTierOption>, Vec<&RoutingTierOption>) =
        match selected_wt_entry
            .as_ref()
            .filter(|entry| !entry.allowed_slots.is_empty())
        {
            Some(entry) => options
                .iter()
                .partition(|option| entry.allows_slot(option.slot)),
            None => (options.iter().collect(), Vec::new()),
        };
    let mut tier_style = LayoutStyle::row().w_full().gap(6.0).align(Align::Stretch);
    tier_style.grid_columns = 2;
    let mut tiers = Element::row(Role::Region)
        .with_label("Expected routing slot")
        .with_style(tier_style);
    for option in allowed_options {
        tiers = tiers.child(build_tile(option));
    }
    let other_slot_names: Vec<&str> = other_options
        .iter()
        .map(|option| option.slot.as_str())
        .collect();
    let other_tiers = (!other_options.is_empty() && flag.show_other_slots).then(|| {
        let mut grid_style = LayoutStyle::row().w_full().gap(6.0).align(Align::Stretch);
        grid_style.grid_columns = 2;
        let mut grid = Element::row(Role::Region)
            .with_label("Other routing slots")
            .with_style(grid_style);
        for option in other_options {
            grid = grid.child(build_tile(option));
        }
        grid
    });
    let header_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(8.0))
        .child(label(
            "Fix classification",
            15.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(spacer())
        .child(
            Element::row(Role::Button)
                .with_test_id("dock-flag-close")
                .with_label("Close")
                .with_tooltip("Close")
                .with_action(DockAction::CloseFlag.into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .w(24.0)
                        .h(24.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_radius(6.0)
                .with_background(if ctx.is_hovered("dock-flag-close") {
                    tokens.bg_surface_hover
                } else {
                    roger_core::Color::TRANSPARENT
                })
                .child(Element::icon(IconKind::X, tokens.text_muted, 13.0)),
        );
    let mut context_box = Element::column(Role::Region)
        .with_label("Thread context")
        .with_style(LayoutStyle::column().w_full().min_w(0.0).p(10.0).gap(4.0))
        .with_background(tokens.bg_surface_hover)
        .with_radius(tokens.radius_md)
        .child(
            label(
                task.title.clone(),
                12.0,
                FontWeight::Medium,
                tokens.text_primary,
            )
            .ellipsis(),
        )
        .child(used_row);
    if let Some(esc) = esc_note {
        context_box = context_box.child(paragraph(esc, 10.0, tokens.text_muted, 1.3));
    }
    context_box = context_box.child(paragraph(
        format!("“{prompt}”"),
        11.0,
        tokens.text_secondary,
        1.4,
    ));

    let wt_select_id = "dock-flag-work-type";
    let wt_open = ctx.ui.popovers.anchor(WORK_TYPE_MENU).is_some();
    let wt_hovered = ctx.is_hovered(wt_select_id) || ctx.is_focused(wt_select_id);
    let mut wt_btn = Element::row(Role::Button)
        .with_test_id(wt_select_id)
        .with_label(format!(
            "Work type: {}",
            selected_wt.unwrap_or("Select work type")
        ))
        .with_action(UiAction::Ui(roger_core::UiCommand::TogglePopover {
            id: WORK_TYPE_MENU.to_string(),
            anchor: roger_core::AnchorTo::Node(wt_select_id.to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .max_w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(if wt_open || wt_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_composer
        })
        .with_border(Border::new(
            1.0,
            if wt_open {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(tokens.radius_sm);
    if let Some(slug) = selected_wt {
        let wt_slot = selected_wt_entry.as_ref().map(|e| e.default_slot);
        wt_btn = wt_btn.child(
            mono_line(slug, 11.0, work_type_color(slug, wt_slot, tokens)).ellipsis(),
        );
        if let Some(slot) = wt_slot {
            wt_btn = wt_btn.child(slot_chip(slot, tokens, BadgeSize::Compact));
        }
    } else {
        wt_btn = wt_btn.child(
            label(
                "Select work type…",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    }
    wt_btn = wt_btn
        .child(spacer())
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));

    let wt_popover = wt_open.then(|| {
        work_type_menu_popover(
            ctx,
            WORK_TYPE_MENU,
            Placement {
                side: Side::Bottom,
                align: Align::Start,
                offset: 4.0,
            },
            ctx.state.available_work_types(),
            selected_wt,
            "dock-flag-work-type",
            |slug| DockAction::SetFlagWorkType(Some(slug)).into(),
        )
    });

    let mut body = card
        .child(header_row)
        .child(paragraph(
            "Saves context so Roger classifies and routes similar prompts better next time.",
            11.5,
            tokens.text_secondary,
            1.4,
        ))
        .child(context_box)
        .child(label(
            "Work type",
            11.5,
            FontWeight::Medium,
            tokens.text_primary,
        ))
        .child(wt_btn)
        .children(wt_popover.flatten())
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .wrapping(),
                )
                .child(
                    label(
                        "Which routing slot should Roger have used?",
                        11.5,
                        FontWeight::Medium,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                )
                .child(super::link_button(
                    ctx,
                    toggle_id,
                    if flag.show_specific {
                        "Use tier default"
                    } else {
                        "Pick specific model ▸"
                    }
                    .to_string(),
                    DockAction::FlagToggleSpecific.into(),
                )),
        )
        .child(tiers);
    if !other_slot_names.is_empty() {
        let toggle_label = if flag.show_other_slots {
            "Hide other slots".to_string()
        } else {
            format!("Show other slots ({})", other_slot_names.join(", "))
        };
        body = body.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center))
                .child(super::link_button(
                    ctx,
                    "dock-flag-other-slots",
                    toggle_label,
                    DockAction::FlagToggleOtherSlots.into(),
                )),
        );
        if let Some(grid) = other_tiers {
            body = body.child(grid);
        }
    }
    if flag.show_specific {
        let select_id = "dock-flag-model";
        let text = chosen.as_ref().map_or_else(
            || format!("Use selected tier default ({tier_model})"),
            |(_, label)| label.clone(),
        );
        body = body.child(
            chip(
                ctx,
                select_id,
                &text,
                false,
                UiAction::Ui(roger_core::UiCommand::TogglePopover {
                    id: MODEL_MENU.to_string(),
                    anchor: roger_core::AnchorTo::Node(select_id.to_string()),
                }),
            )
            .with_label(format!("Specific model override: {text}")),
        );
        if ctx.ui.popovers.anchor(MODEL_MENU).is_some() {
            let mut items = vec![MenuItem::new(
                "dock-flag-model-default",
                format!("Use selected tier default ({tier_model})"),
                DockAction::FlagSpecific(String::new()).into(),
            )];
            items.extend(
                ctx.state
                    .routing_model_choices()
                    .into_iter()
                    .map(|(value, label)| {
                        MenuItem::new(
                            format!("dock-flag-model-{value}"),
                            label,
                            DockAction::FlagSpecific(value.clone()).into(),
                        )
                        .checked(value == flag.specific)
                    }),
            );
            body = body.children(menu(
                ctx.ui,
                MODEL_MENU,
                Placement {
                    side: Side::Bottom,
                    ..Default::default()
                },
                items,
                tokens,
            ));
        }
    }
    let reason = ctx.state.field_text(DOCK_FLAG_REASON);
    let mut presets = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).wrapping().min_w(0.0));
    let mut more_presets = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(5.0).wrapping().min_w(0.0));
    for (index, preset) in ROUTING_REASON_PRESETS.iter().enumerate() {
        let tile = chip(
            ctx,
            &format!("dock-flag-reason-{}", preset.id),
            preset.label,
            reason.trim() == preset.reason,
            DockAction::FlagReason(preset.reason.to_string()).into(),
        );
        if index < 2 {
            presets = presets.child(tile);
        } else {
            more_presets = more_presets.child(tile);
        }
    }
    let model_changed = ctx.state.flag_changes_model();
    let can_submit = ctx.state.flag_has_changes();
    let submitting = ctx.state.is_loading(TaskCommand::SubmitRoutingFeedback {
        task_id: task.id.clone(),
        body: Default::default(),
    });
    body = body
        .child(label(
            "Why? (optional)",
            11.5,
            FontWeight::Medium,
            tokens.text_primary,
        ))
        .child(presets)
        .child(more_presets)
        .child(boxed(
            ctx,
            DOCK_FLAG_REASON,
            text_field(
                ctx.ui,
                DOCK_FLAG_REASON,
                FieldProps {
                    value: Some(reason),
                    placeholder: "Optional note explaining why this classification fits better…",
                    size: tokens.size_sm,
                    lines: 2..=4,
                    submit_key: SubmitKey::CmdEnter,
                    on_submit: Some(DockAction::FlagSubmit.into()),
                    ..Default::default()
                },
                tokens,
            )
            .with_label("Why?"),
        ));
    if can_switch_thread_model(task.status) && model_changed {
        let (switch_label, note) = if task.status == OrchTaskStatus::Running {
            (
                format!("Restart running turn on {target}"),
                "Stops the in-flight turn and restarts it on the selected model.",
            )
        } else {
            (
                format!("Switch this thread to {target} now"),
                "Updates this thread so its next turn runs on the selected model.",
            )
        };
        body = body
            .child(check_row(
                ctx,
                "dock-flag-switch".to_string(),
                &switch_label,
                "",
                flag.switch_now,
                DockAction::FlagToggleSwitch.into(),
            ))
            .child(paragraph(note, 10.0, tokens.text_muted, 1.3));
    }
    let expected_slot = chosen
        .is_none()
        .then(|| RoutingSlot::parse_legacy_tier(&flag.tier))
        .flatten();
    let status_preview = flag_save_preview(
        task.work_type.as_deref(),
        actual,
        selected_wt,
        expected_slot,
        selected_wt_entry.as_ref(),
        chosen.is_some() && model_changed,
    );
    let footer_button = |id: &str, text: &str, variant, action: UiAction| {
        button(
            id,
            text,
            variant,
            None,
            action,
            ctx.is_hovered(id),
            ctx.is_focused(id),
            tokens,
        )
    };
    body.child(
        paragraph(status_preview, 10.5, tokens.text_muted, 1.35)
            .with_test_id("dock-flag-status-preview"),
    )
    .child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).justify(Justify::End))
            .child(footer_button(
                "dock-flag-cancel",
                "Cancel",
                ButtonVariant::Ghost,
                DockAction::CloseFlag.into(),
            ))
            .child(
                button(
                    "dock-flag-submit",
                    if submitting {
                        "Saving…"
                    } else {
                        "Save routing feedback"
                    },
                    ButtonVariant::Primary,
                    Some(IconKind::Flag),
                    DockAction::FlagSubmit.into(),
                    ctx.is_hovered("dock-flag-submit"),
                    ctx.is_focused("dock-flag-submit"),
                    tokens,
                )
                .with_disabled(submitting || !can_submit),
            ),
    )
}

fn remove_dialog(ctx: &RenderCtx<'_>) -> Option<Element> {
    let id = ctx.state.features.dock.confirm_remove.as_ref();
    dialog_modal(
        ctx,
        DialogSpec {
            id: REMOVE_MODAL,
            open: id.is_some(),
            dismiss: Some(DockAction::CancelRemove.into()),
            autofocus: None,
            top_anchored: false,
        },
        || {
            let tokens = ctx.tokens;
            let task = id.and_then(|id| ctx.state.task_by_id(id));
            let card = Element::column(Role::Dialog)
                .with_label("Remove thread")
                .with_style(LayoutStyle::column().w(420.0).max_w_full().p(18.0).gap(12.0))
                .with_background(tokens.bg_surface)
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_radius(12.0);
            let Some(task) = task else {
                return card;
            };
            let footer_button = |id: &str, text: &str, variant, action: DockAction| {
                button(
                    id,
                    text,
                    variant,
                    None,
                    action.into(),
                    ctx.is_hovered(id),
                    ctx.is_focused(id),
                    tokens,
                )
            };
            card.child(Element::text(
                format!("Remove “{}”?", task.title),
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 15.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.35,
                    color: tokens.text_strong,
                    align: roger_core::TextAlign::Left,
                    wrap: true,
                },
            ))
            .child(paragraph(
                "It may hold work that is not merged. Removing the thread deletes that work.",
                11.5,
                tokens.text_secondary,
                1.4,
            ))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(8.0).justify(Justify::End))
                    .child(footer_button(
                        "dock-remove-keep",
                        "Keep thread",
                        ButtonVariant::Ghost,
                        DockAction::CancelRemove,
                    ))
                    .child(footer_button(
                        "dock-remove-confirm",
                        "Remove thread",
                        ButtonVariant::Danger,
                        DockAction::ConfirmRemove(task.id.clone()),
                    )),
            )
        },
    )
}

pub(super) fn overlays(dock: &Dock<'_, '_>) -> Vec<Element> {
    let ctx = dock.ctx;
    [
        context_menu(ctx),
        block_picker(ctx),
        flag_dialog(ctx),
        remove_dialog(ctx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn flag_dialog(ctx: &RenderCtx<'_>) -> Option<Element> {
    let open = ctx.state.features.dock.flag.is_some();
    dialog_modal(
        ctx,
        DialogSpec {
            id: FLAG_MODAL,
            open,
            dismiss: Some(DockAction::CloseFlag.into()),
            autofocus: None,
            top_anchored: false,
        },
        || flag_card(ctx),
    )
}
