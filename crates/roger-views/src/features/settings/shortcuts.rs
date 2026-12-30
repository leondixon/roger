use super::widgets::{column, fill, row, wrapping_row, View};
use super::Section;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, RecordTarget, Role,
    SettingsAction, TextAlign, TextStyle,
};
use roger_kit::{divider, label, spacer, split_wrapping_row, ButtonVariant, MenuItem};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::settings::command_name;
use roger_state::logic::integrations::shortcuts::{
    format_accelerator, ShortcutAction, ShortcutBinding, ShortcutCommand, BUILTIN_SHORTCUTS,
};

const NEW_KEYS: &str = "shortcut-new-keys";

fn shown(keys: &str) -> String {
    format_accelerator(keys, cfg!(target_os = "macos"))
}

pub(super) fn build(view: &View<'_>) -> Section {
    let mut blocks = Vec::new();
    if view.show("shortcuts-custom") {
        blocks.push(custom(view));
    }
    if view.show("shortcuts-builtin") {
        blocks.push(builtin(view));
    }
    Section {
        actions: Vec::new(),
        blocks,
    }
}

fn recorder_button(
    view: &View<'_>,
    id: &str,
    aria_label: String,
    prompt: &str,
    suffix: Option<&str>,
    action: SettingsAction,
) -> Element {
    let tokens = view.tokens;
    let mut rec = row(6.0)
        .with_role(Role::Button)
        .with_test_id(id)
        .with_label(aria_label)
        .with_style(
            LayoutStyle::row()
                .h(26.0)
                .padding(Edges::xy(9.0, 0.0))
                .gap(6.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.focus_ring))
        .with_radius(tokens.radius_sm)
        .with_action(action.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .capture_keys()
        .child(label(prompt, 12.0, FontWeight::Medium, tokens.text_strong).ellipsis())
        .child(view.kbd("Esc", true));
    if let Some(suffix) = suffix {
        rec = rec.child(label(suffix, 12.0, FontWeight::Regular, tokens.text_muted));
    }
    rec
}

fn custom(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let draft = &view.state.features.settings.draft;
    let adding = draft.new_shortcut.is_some();
    let add = (!adding).then(|| {
        view.card_button(
            "shortcut-add",
            "Add shortcut",
            ButtonVariant::Secondary,
            Some(IconKind::Plus),
            SettingsAction::ShowShortcutForm(true),
        )
    });
    let mut card = view
        .card("settings-shortcuts-custom")
        .child(view.card_header(
            IconKind::Keyboard,
            super::search::entry("shortcuts-custom").label,
            add.into_iter().collect(),
        ))
        .child(view.card_detail(
            "Give app actions your own shortcuts. Click any shortcut to rebind it.",
        ));

    let shortcuts = &view.state.prefs.shortcuts;
    if shortcuts.is_empty() {
        card = card.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().py(2.0).shrink(0.0))
                .child(view.text_lh(
                    "No custom shortcuts yet. Click “Add shortcut” to create one.",
                    12.5,
                    FontWeight::Regular,
                    1.45,
                    tokens.text_muted,
                )),
        );
    } else {
        card = card.child(
            column(6.0)
                .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                .children(shortcuts.iter().map(|shortcut| binding(view, shortcut))),
        );
    }
    let error = draft.record_error.as_deref();
    if let Some(error) = error.filter(|_| !adding) {
        card = card.child(view.status(error, tokens.warning));
    }
    if let Some(new) = &draft.new_shortcut {
        let commands = || {
            ShortcutCommand::ALL
                .into_iter()
                .map(|command| {
                    let name = command_name(command);
                    MenuItem::new(
                        format!("shortcut-new-command-{name}"),
                        command.label(),
                        SettingsAction::SetShortcutCommand(name.clone()).into(),
                    )
                    .hint(command.description())
                    .checked(command == new.command)
                })
                .collect()
        };
        let record = SettingsAction::Record(RecordTarget::NewShortcut);
        let keys = if draft.recording == Some(RecordTarget::NewShortcut) {
            recorder_button(
                view,
                NEW_KEYS,
                "Shortcut".to_string(),
                "Press shortcut…",
                Some("to cancel"),
                record,
            )
        } else if !new.keys.is_empty() {
            let text = shown(&new.keys);
            let hovered = view.ctx.ui.is_hovered(NEW_KEYS);
            let mut trigger = row(0.0)
                .with_role(Role::Button)
                .with_test_id(NEW_KEYS)
                .with_label("Shortcut")
                .with_value(text.clone())
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(4.0, 2.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_radius(tokens.radius_sm)
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_subtle
                    } else {
                        Color::TRANSPARENT
                    },
                ))
                .with_action(record.into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .child(view.kbd(&text, false));
            if hovered {
                trigger = trigger.with_background(tokens.bg_surface_hover);
            }
            trigger
        } else {
            let hovered = view.ctx.ui.is_hovered(NEW_KEYS);
            let mut trigger = row(0.0)
                .with_role(Role::Button)
                .with_test_id(NEW_KEYS)
                .with_label("Shortcut")
                .with_value("Click to record…")
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(6.0, 2.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_radius(tokens.radius_sm)
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_action(record.into())
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .child(label(
                    "Click to record…",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ));
            if hovered {
                trigger = trigger.with_background(tokens.bg_surface_hover);
            }
            trigger
        };
        let save = if new.keys.is_empty() {
            view.disabled_button("shortcut-save", "Save shortcut", ButtonVariant::Primary)
        } else {
            view.button(
                "shortcut-save",
                "Save shortcut",
                ButtonVariant::Primary,
                None,
                SettingsAction::SaveNewShortcut,
            )
        };
        let add_row = |name: &str, control: Element| {
            split_wrapping_row(12.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(12.0)
                        .align(Align::Center)
                        .justify(Justify::SpaceBetween)
                        .wrapping()
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(label(
                    name,
                    12.5,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(control)
        };
        card = card.child(
            column(10.0)
                .with_test_id("shortcut-new")
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(12.0, 10.0))
                        .gap(10.0)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_radius(tokens.radius_md)
                .child(add_row(
                    "Action",
                    view.select(
                        "shortcut-new-command",
                        "Action",
                        new.command.label(),
                        commands,
                    ),
                ))
                .child(add_row("Shortcut", keys))
                .children(error.map(|error| view.status(error, tokens.warning)))
                .child(
                    row(8.0)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                                .gap(8.0)
                                .align(Align::Center),
                        )
                        .child(spacer())
                        .child(view.button(
                            "shortcut-cancel",
                            "Cancel",
                            ButtonVariant::Ghost,
                            None,
                            SettingsAction::ShowShortcutForm(false),
                        ))
                        .child(save),
                ),
        );
    }
    card
}

fn binding(view: &View<'_>, shortcut: &ShortcutBinding) -> Element {
    let tokens = view.tokens;
    let ShortcutAction::Command { command } = shortcut.action;
    let action = command.label();
    let id = &shortcut.id;
    let save = |command: ShortcutCommand, enabled: bool| SettingsAction::SaveShortcut {
        id: Some(id.clone()),
        keys: shortcut.keys.clone(),
        command: command_name(command),
        enabled,
    };
    let select = format!("shortcut-command-{id}");
    let commands = || {
        ShortcutCommand::ALL
            .into_iter()
            .map(|each| {
                MenuItem::new(
                    format!("{select}-{}", command_name(each)),
                    each.label(),
                    save(each, shortcut.enabled).into(),
                )
                .hint(each.description())
                .checked(each == command)
            })
            .collect()
    };

    let keys_id = format!("shortcut-keys-{id}");
    let target = RecordTarget::Shortcut(id.clone());
    let record = SettingsAction::Record(target.clone());
    let keys = shown(&shortcut.keys);
    let recording = view.state.features.settings.draft.recording.as_ref() == Some(&target);
    let keys_el = if recording {
        recorder_button(
            view,
            &keys_id,
            format!("Record new shortcut for {action}"),
            "Press keys…",
            None,
            record,
        )
    } else {
        let hovered = view.ctx.ui.is_hovered(&keys_id);
        let mut trigger = row(0.0)
            .with_role(Role::Button)
            .with_test_id(keys_id.clone())
            .with_label(format!(
                "Change shortcut for {action} (currently {keys})"
            ))
            .with_tooltip("Click to rebind")
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(4.0, 2.0))
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_sm)
            .with_border(Border::new(
                1.0,
                if hovered {
                    tokens.border_subtle
                } else {
                    Color::TRANSPARENT
                },
            ))
            .with_action(record.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(view.kbd(&keys, false));
        if hovered {
            trigger = trigger.with_background(tokens.bg_surface_hover);
        }
        trigger
    };

    let left = row(10.0)
        .with_style(
            LayoutStyle::row()
                .gap(10.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full(),
        )
        .child(Element::icon(IconKind::Command, tokens.text_muted, 13.0))
        .child(view.select(&select, "Action for shortcut", action, commands));
    let right = wrapping_row(8.0)
        .child(keys_el)
        .child(view.switch(
            &format!("shortcut-enabled-{id}"),
            &format!("Enable shortcut for {action}"),
            shortcut.enabled,
            save(command, !shortcut.enabled),
        ))
        .child(view.danger_icon_button(
            &format!("shortcut-delete-{id}"),
            &format!("Delete shortcut for {action}"),
            IconKind::Trash2,
            SettingsAction::RemoveShortcut(id.clone()),
        ));
    let mut row_el = split_wrapping_row(10.0)
        .with_test_id(format!("shortcut-{id}"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(8.0, 6.0))
                .gap(10.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(left)
        .child(right);
    if !shortcut.enabled {
        row_el = row_el.with_effects(0.55, 0.0, 0.0);
    }
    row_el
}

fn builtin(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    let last = BUILTIN_SHORTCUTS.len().saturating_sub(1);
    let mut list = column(6.0).with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
    for (i, item) in BUILTIN_SHORTCUTS.iter().enumerate() {
        let entry = row(12.0)
            .with_test_id(item.id)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(8.0, 5.0))
                    .gap(12.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(
                fill(1.0)
                    .child(
                        Element::text(
                            item.label,
                            TextStyle {
                                font: FontKind::Sans,
                                size: 13.0,
                                weight: FontWeight::Medium,
                                line_height: 1.45,
                                color: tokens.text_primary,
                                align: TextAlign::Left,
                                wrap: false,
                            },
                        )
                        .ellipsis(),
                    )
                    .child(
                        Element::text(
                            item.description,
                            TextStyle {
                                font: FontKind::Sans,
                                size: 11.5,
                                weight: FontWeight::Regular,
                                line_height: 1.45,
                                color: tokens.text_muted,
                                align: TextAlign::Left,
                                wrap: true,
                            },
                        )
                        .with_style(LayoutStyle::default().min_w(0.0).max_w_full()),
                    ),
            )
            .child(view.kbd(&shown(item.keys), false));
        list = list.child(if i < last {
            column(0.0)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(entry)
                .child(divider(tokens))
        } else {
            entry
        });
    }
    view.card("settings-shortcuts-builtin")
        .child(view.card_header(
            IconKind::Command,
            super::search::entry("shortcuts-builtin").label,
            Vec::new(),
        ))
        .child(view.card_detail("Standard app shortcuts available throughout Roger."))
        .child(list)
}
