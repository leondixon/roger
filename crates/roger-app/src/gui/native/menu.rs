use roger_core::{HitRegion, NativeAction, SettingsSection, SetupStep, UiAction};
use roger_shell::menu::{ContextTarget, MenuCommand};

/// The commands the app carries out. Editing commands that are missing here still work in web pages
/// and dialogs, where macOS performs them.
pub const APP_COMMANDS: &[MenuCommand] = &[
    MenuCommand::CheckForUpdates,
    MenuCommand::Setup,
    MenuCommand::Settings,
    MenuCommand::Quit,
    MenuCommand::NewRequest,
    MenuCommand::NewWindow,
    MenuCommand::Close,
    MenuCommand::Paste,
    MenuCommand::PasteAndMatchStyle,
    MenuCommand::ToggleThreads,
    MenuCommand::Reload,
    MenuCommand::ActualSize,
    MenuCommand::ZoomIn,
    MenuCommand::ZoomOut,
    MenuCommand::ToggleFullscreen,
    MenuCommand::KeyboardShortcuts,
];

pub fn ui_actions(command: MenuCommand) -> Option<Vec<UiAction>> {
    Some(match command {
        MenuCommand::NewRequest => vec![UiAction::CloseOverlay, UiAction::FocusComposer],
        MenuCommand::Settings => vec![UiAction::OpenSettings(SettingsSection::General)],
        MenuCommand::Setup => vec![UiAction::OpenSetup(SetupStep::Engines)],
        MenuCommand::ToggleThreads => vec![UiAction::ToggleThreadsDock],
        MenuCommand::Reload => vec![UiAction::ReloadTokens, UiAction::ReloadViews],
        _ => return None,
    })
}

pub fn context_target(hit: Option<&HitRegion>) -> ContextTarget {
    match hit.and_then(|region| region.action.as_ref()) {
        Some(UiAction::FocusInput(_) | UiAction::FocusComposer) => ContextTarget {
            is_editable: true,
            can_paste: true,
            ..Default::default()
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
    use roger_core::{CursorKind, NodeId, Rect, TextInputTarget};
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
        let menu_for = |action| context_menu(&context_target(Some(&region(action)))).len();
        assert_eq!(menu_for(UiAction::FocusInput(TextInputTarget::Launcher)), 9);
        let link = |url: &str| UiAction::Native(NativeAction::OpenExternal(url.into()));
        assert_eq!(menu_for(link("https://a.b")), 2);
        assert_eq!(menu_for(link("file:///etc/passwd")), 0);
        assert_eq!(menu_for(UiAction::CloseOverlay), 0);
        assert!(context_menu(&context_target(None)).is_empty());
    }

    #[test]
    fn every_command_that_changes_the_ui_is_enabled_in_the_menu() {
        for command in [
            MenuCommand::NewRequest,
            MenuCommand::Settings,
            MenuCommand::Setup,
            MenuCommand::ToggleThreads,
            MenuCommand::Reload,
        ] {
            assert!(ui_actions(command).is_some() && APP_COMMANDS.contains(&command));
        }
        assert!(ui_actions(MenuCommand::Quit).is_none());
    }
}
