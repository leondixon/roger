use super::widgets::{column, fill, row, View};
use super::Section;
use roger_core::{FontWeight, IconKind, RecordTarget, SettingsAction};
use roger_kit::{kbd_chip, label, ButtonVariant, MenuItem};
use roger_layout::Element;
use roger_state::features::settings::command_name;
use roger_state::logic::integrations::shortcuts::{
    format_accelerator, ShortcutBinding, ShortcutAction, ShortcutCommand, BUILTIN_SHORTCUTS,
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

fn custom(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let adding = draft.new_shortcut.is_some();
    let add = (!adding).then(|| {
        view.button(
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
            IconKind::Terminal,
            super::search::entry("shortcuts-custom").label,
            add.into_iter().collect(),
        ))
        .child(view.detail("Give app actions your own shortcuts. Click any shortcut to rebind it."));

    let shortcuts = &view.state.prefs.shortcuts;
    if shortcuts.is_empty() {
        card = card.child(
            view.muted("No custom shortcuts yet. Click “Add shortcut” to create one."),
        );
    } else {
        card = card.children(shortcuts.iter().map(|shortcut| binding(view, shortcut)));
    }
    let error = draft.record_error.as_deref();
    if let Some(error) = error.filter(|_| !adding) {
        card = card.child(view.error(error));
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
                    .checked(command == new.command)
                })
                .collect()
        };
        let record = SettingsAction::Record(RecordTarget::NewShortcut);
        let keys = if draft.recording == Some(RecordTarget::NewShortcut) {
            view.button(
                NEW_KEYS,
                "Press shortcut… Esc to cancel",
                ButtonVariant::Secondary,
                None,
                record,
            )
            .with_label("Shortcut")
            .capture_keys()
        } else {
            let text = if new.keys.is_empty() {
                "Click to record…".to_string()
            } else {
                shown(&new.keys)
            };
            view.button(NEW_KEYS, &text, ButtonVariant::Secondary, None, record)
                .with_label("Shortcut")
                .with_value(text)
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
        card = card.child(
            column(8.0)
                .with_test_id("shortcut-new")
                .child(view.form_row(
                    "Action",
                    view.select(
                        "shortcut-new-command",
                        "Action",
                        new.command.label(),
                        commands,
                    ),
                ))
                .child(view.form_row("Shortcut", keys))
                .children(error.map(|error| view.error(error)))
                .child(
                    row(8.0)
                        .child(fill(0.0))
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
                .checked(each == command)
            })
            .collect()
    };

    let keys_id = format!("shortcut-keys-{id}");
    let target = RecordTarget::Shortcut(id.clone());
    let record = SettingsAction::Record(target.clone());
    let keys = shown(&shortcut.keys);
    let recording = view.state.features.settings.draft.recording.as_ref() == Some(&target);
    let keys = if recording {
        view.button(
            &keys_id,
            "Press keys… Esc",
            ButtonVariant::Secondary,
            None,
            record,
        )
        .with_label(format!("Record new shortcut for {action}"))
        .capture_keys()
    } else {
        view.button(&keys_id, &keys, ButtonVariant::Ghost, None, record)
            .with_label(format!(
                "Change shortcut for {action} (currently {keys})"
            ))
            .with_tooltip("Click to rebind")
    };

    row(8.0)
        .with_test_id(format!("shortcut-{id}"))
        .child(fill(0.0).child(view.select(
            &select,
            "Action for shortcut",
            action,
            commands,
        )))
        .child(keys)
        .child(view.switch(
            &format!("shortcut-enabled-{id}"),
            &format!("Enable shortcut for {action}"),
            shortcut.enabled,
            save(command, !shortcut.enabled),
        ))
        .child(view.icon_button(
            &format!("shortcut-delete-{id}"),
            &format!("Delete shortcut for {action}"),
            IconKind::X,
            SettingsAction::RemoveShortcut(id.clone()),
        ))
}

fn builtin(view: &View<'_>) -> Element {
    let tokens = view.tokens;
    view.card("settings-shortcuts-builtin")
        .child(view.card_header(
            IconKind::Terminal,
            super::search::entry("shortcuts-builtin").label,
            Vec::new(),
        ))
        .child(view.detail("Standard app shortcuts available throughout Roger."))
        .children(BUILTIN_SHORTCUTS.iter().map(|item| {
            row(10.0)
                .with_test_id(item.id)
                .child(
                    fill(1.0)
                        .child(label(
                            item.label,
                            12.5,
                            FontWeight::Medium,
                            tokens.text_primary,
                        ))
                        .child(view.muted(item.description)),
                )
                .child(kbd_chip(&shown(item.keys), false, tokens))
        }))
}
