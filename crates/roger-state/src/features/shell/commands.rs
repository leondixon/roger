use crate::{AppState, BackendEffect};
use roger_core::{
    CanvasMode, CompactTab, DockAction, SettingsSection, ShellCommand, TextInputTarget, UiAction,
    UiCommand,
};

impl AppState {
    pub(super) fn set_compact_tab(&mut self, tab: CompactTab) {
        if self.features.shell.compact_tab == tab {
            return;
        }
        let leaving_linear = self.features.shell.compact_tab == CompactTab::Linear;
        self.features.shell.compact_tab = tab;
        match tab {
            CompactTab::Cards => {
                self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Cards));
            }
            CompactTab::Orbit => {
                self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Orbit25));
            }
            CompactTab::Linear => {
                if !self.linear_pane_open {
                    self.apply_action_inner(UiAction::ToggleLinearPane);
                }
            }
            CompactTab::Threads | CompactTab::More => {}
        }
        if leaving_linear && tab != CompactTab::Linear && self.linear_pane_open {
            self.linear_pane_open = false;
        }
    }

    pub fn has_shell_dialog(&self) -> bool {
        let shell = &self.features.shell;
        self.settings_open
            || self.setup_open
            || shell.search.is_some()
            || shell.project_editor.is_some()
            || shell.api_keys.dialog.open
            || shell.lightbox.is_some()
            || self.features.dock.flag.is_some()
            || self.features.dock.confirm_remove.is_some()
    }

    // why: nothing opens a second dialog or acts behind one.
    pub(super) fn run_command(&mut self, command: ShellCommand) -> Option<BackendEffect> {
        let blocked = match command {
            ShellCommand::StopReply => false,
            ShellCommand::Search if self.features.shell.search.is_some() => {
                self.features.shell.search = None;
                return None;
            }
            ShellCommand::Search | ShellCommand::NewRequest => self.has_shell_dialog(),
            _ => self.has_shell_dialog() || self.inspector_open(),
        };
        if blocked {
            return None;
        }
        self.perform(command)
    }

    pub(super) fn perform(&mut self, command: ShellCommand) -> Option<BackendEffect> {
        let action = match command {
            ShellCommand::NewRequest => {
                if self.inspector_open() {
                    self.apply_action_inner(UiAction::CloseInspector);
                }
                self.active_input = TextInputTarget::Launcher;
                self.pending_effects
                    .push(BackendEffect::Ui(UiCommand::Focus {
                        id: "launcher-input".into(),
                    }));
                return None;
            }
            ShellCommand::Search => {
                self.open_search();
                return None;
            }
            ShellCommand::StopReply => {
                if !self.is_roger_replying() {
                    return None;
                }
                roger_core::ComposerAction::StopReply.into()
            }
            ShellCommand::ToggleThreads => UiAction::ToggleThreadsDock,
            ShellCommand::ToggleLinear => UiAction::ToggleLinearPane,
            ShellCommand::ToggleTheme => UiAction::CycleTheme,
            ShellCommand::TogglePerformance => DockAction::TogglePerfReadout.into(),
            ShellCommand::Settings => UiAction::OpenSettings(SettingsSection::General),
        };
        self.apply_action_inner(action)
    }
}
