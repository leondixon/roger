use roger_core::{
    HitRegion, KeyCode, NativeAction, SetupStep, ShellAction, ShellCommand, UiAction,
};
use roger_kit::editor::EditCommand;
use roger_kit::EditState;
use roger_shell::menu::{
    application_menu, AppMenuOptions, ContextTarget, MenuCommand, MenuItem,
};

/// The commands the app carries out. The editing commands follow the focused text field, see
/// [`can_edit`]. In web pages and dialogs macOS performs them.
pub const APP_COMMANDS: &[MenuCommand] = &[
    MenuCommand::CheckForUpdates,
    MenuCommand::Setup,
    MenuCommand::Settings,
    MenuCommand::Quit,
    MenuCommand::NewRequest,
    MenuCommand::NewWindow,
    MenuCommand::Close,
    MenuCommand::Undo,
    MenuCommand::Redo,
    MenuCommand::Cut,
    MenuCommand::Copy,
    MenuCommand::Paste,
    MenuCommand::PasteAndMatchStyle,
    MenuCommand::Delete,
    MenuCommand::SelectAll,
    MenuCommand::ToggleThreads,
    MenuCommand::Search,
    MenuCommand::StopReply,
    MenuCommand::Reload,
    MenuCommand::ActualSize,
    MenuCommand::ZoomIn,
    MenuCommand::ZoomOut,
    MenuCommand::ToggleFullscreen,
    MenuCommand::KeyboardShortcuts,
];

pub fn ui_actions(command: MenuCommand) -> Option<Vec<UiAction>> {
    Some(match command {
        MenuCommand::NewRequest => vec![ShellAction::Run(ShellCommand::NewRequest).into()],
        MenuCommand::Settings => vec![ShellAction::Run(ShellCommand::Settings).into()],
        MenuCommand::Search => vec![ShellAction::Run(ShellCommand::Search).into()],
        MenuCommand::StopReply => vec![ShellAction::Run(ShellCommand::StopReply).into()],
        MenuCommand::Setup => vec![UiAction::OpenSetup(SetupStep::Engines)],
        MenuCommand::ToggleThreads => vec![ShellAction::Run(ShellCommand::ToggleThreads).into()],
        MenuCommand::Reload => vec![UiAction::ReloadTokens, UiAction::ReloadViews],
        _ => return None,
    })
}

// why: a menu's key equivalent fires before the window sees the key, so while a shortcut is being
// recorded the menu has to hand the key on instead of acting on it.
pub fn recorded_key(command: MenuCommand) -> Option<UiAction> {
    if command == MenuCommand::Quit {
        return None;
    }
    let options = AppMenuOptions {
        can_update: true,
        is_dev: true,
    };
    let accelerator = application_menu(options, |_| true)
        .ok()?
        .into_iter()
        .flat_map(|menu| menu.items)
        .find_map(|item| match item {
            MenuItem::Command {
                command: found,
                accelerator,
                ..
            } if found == command => accelerator,
            _ => None,
        })?;
    Some(UiAction::KeyCaptured {
        id: String::new(),
        key: KeyCode::Char(accelerator.key.character),
        modifiers: accelerator.modifiers,
    })
}

pub fn edit_command(command: MenuCommand) -> Option<EditCommand> {
    Some(match command {
        MenuCommand::Undo => EditCommand::Undo,
        MenuCommand::Redo => EditCommand::Redo,
        MenuCommand::Cut => EditCommand::Cut,
        MenuCommand::Copy => EditCommand::Copy,
        MenuCommand::Paste => EditCommand::Paste,
        MenuCommand::PasteAndMatchStyle => EditCommand::PasteText,
        MenuCommand::Delete => EditCommand::DeleteSelection,
        MenuCommand::SelectAll => EditCommand::SelectAll,
        _ => return None,
    })
}

/// Whether an editing command would do something in the focused field. `None` for commands that do
/// not depend on it: pasting without a focused field goes where typing goes.
pub fn can_edit(command: MenuCommand, state: Option<EditState>) -> Option<bool> {
    let state = state.unwrap_or_default();
    match command {
        MenuCommand::Undo => Some(state.can_undo),
        MenuCommand::Redo => Some(state.can_redo),
        MenuCommand::Cut | MenuCommand::Copy | MenuCommand::Delete => Some(state.has_selection),
        MenuCommand::SelectAll => Some(state.has_text),
        _ => None,
    }
}

/// `editor` is the state of the focused field, which a right click on a field makes the clicked one.
pub fn context_target(hit: Option<&HitRegion>, editor: Option<EditState>) -> ContextTarget {
    match hit.and_then(|region| region.action.as_ref()) {
        Some(UiAction::FocusInput(_) | UiAction::FocusComposer) => ContextTarget {
            is_editable: true,
            can_undo: editor.is_some_and(|e| e.can_undo),
            can_redo: editor.is_some_and(|e| e.can_redo),
            has_selection: editor.is_some_and(|e| e.has_selection),
            can_select_all: editor.is_some_and(|e| e.has_text),
            can_paste: true,
            link: None,
        },
        Some(UiAction::Native(NativeAction::OpenExternal(url))) => ContextTarget {
            link: Some(url.clone()),
            ..Default::default()
        },
        _ => ContextTarget::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{CursorKind, NodeId, RecordTarget, Rect, SettingsAction, TextInputTarget};
    use roger_state::AppState;
    use roger_shell::menu::context_menu;

    fn region(action: UiAction) -> HitRegion {
        HitRegion {
            node_id: NodeId(1),
            test_id: None,
            bounds: Rect::new(0.0, 0.0, 10.0, 10.0),
            action: Some(action),
            focusable: true,
            cursor: CursorKind::Default,
        }
    }

    #[test]
    fn a_right_click_offers_paste_in_inputs_and_link_items_on_links() {
        let menu_for = |action| context_menu(&context_target(Some(&region(action)), None)).len();
        assert_eq!(menu_for(UiAction::FocusInput(TextInputTarget::Launcher)), 9);
        let link = |url: &str| UiAction::Native(NativeAction::OpenExternal(url.into()));
        assert_eq!(menu_for(link("https://a.b")), 2);
        assert_eq!(menu_for(link("file:///etc/passwd")), 0);
        assert_eq!(menu_for(UiAction::CloseOverlay), 0);
        assert!(context_menu(&context_target(None, None)).is_empty());
    }

    #[test]
    fn editing_commands_follow_the_focused_field() {
        let editing = [
            MenuCommand::Undo,
            MenuCommand::Redo,
            MenuCommand::Cut,
            MenuCommand::Copy,
            MenuCommand::Paste,
            MenuCommand::PasteAndMatchStyle,
            MenuCommand::Delete,
            MenuCommand::SelectAll,
        ];
        let enabled = |state| {
            editing
                .into_iter()
                .filter(|c| can_edit(*c, state).unwrap_or(APP_COMMANDS.contains(c)))
                .collect::<Vec<_>>()
        };
        assert!(editing.iter().all(|c| edit_command(*c).is_some()));
        let paste = [MenuCommand::Paste, MenuCommand::PasteAndMatchStyle];
        assert_eq!(enabled(None), paste);
        let typed = EditState {
            can_undo: true,
            has_text: true,
            ..Default::default()
        };
        assert_eq!(
            enabled(Some(typed)),
            [&[MenuCommand::Undo], &paste[..], &[MenuCommand::SelectAll]].concat()
        );
        let field = region(UiAction::FocusComposer);
        let target = context_target(Some(&field), Some(typed));
        assert!(target.can_undo && target.can_select_all && !target.has_selection);
    }

    #[test]
    fn menu_keys_are_recorded_instead_of_run_while_recording() {
        let mut state = AppState::demo();
        state.apply_action(ShellAction::Run(ShellCommand::Settings).into());
        for command in [
            MenuCommand::NewRequest,
            MenuCommand::Search,
            MenuCommand::Settings,
            MenuCommand::ToggleThreads,
            MenuCommand::StopReply,
        ] {
            state.apply_action(SettingsAction::Record(RecordTarget::NewShortcut).into());
            let key = recorded_key(command).expect("the menu item has a key");
            state.apply_action(key);
            let draft = &state.features.settings.draft;
            assert!(draft.record_error.is_some(), "{command:?} was not recorded");
            assert!(state.settings_open && state.features.shell.search.is_none());
        }
        assert!(recorded_key(MenuCommand::Quit).is_none());
        assert!(recorded_key(MenuCommand::Setup).is_none());
    }

    #[test]
    fn every_command_that_changes_the_ui_is_enabled_in_the_menu() {
        for command in [
            MenuCommand::NewRequest,
            MenuCommand::Settings,
            MenuCommand::Setup,
            MenuCommand::ToggleThreads,
            MenuCommand::Search,
            MenuCommand::StopReply,
            MenuCommand::Reload,
        ] {
            assert!(ui_actions(command).is_some() && APP_COMMANDS.contains(&command));
        }
        assert!(ui_actions(MenuCommand::Quit).is_none());
    }
}
