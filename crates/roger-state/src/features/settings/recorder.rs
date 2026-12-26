use super::NewShortcut;
use crate::logic::integrations::shortcuts::{
    record_accelerator, KeyPress, RecordedKeys, ShortcutCommand,
};
use crate::{AppState, BackendEffect};
use roger_core::{KeyCode, Modifiers, NativeAction, RecordTarget, UiCommand};
use serde_json::Value;

fn key_names(key: KeyCode) -> (&'static str, String) {
    let named = |name: &'static str| (name, name.to_string());
    match key {
        KeyCode::Char(c) => ("", c.to_string()),
        KeyCode::Enter => named("Enter"),
        KeyCode::Backspace => named("Backspace"),
        KeyCode::Delete => named("Delete"),
        KeyCode::Up => named("ArrowUp"),
        KeyCode::Down => named("ArrowDown"),
        KeyCode::Left => named("ArrowLeft"),
        KeyCode::Right => named("ArrowRight"),
        KeyCode::Escape => named("Escape"),
        KeyCode::Tab => named("Tab"),
        KeyCode::Home => named("Home"),
        KeyCode::End => named("End"),
        KeyCode::PageUp => named("PageUp"),
        KeyCode::PageDown => named("PageDown"),
    }
}

pub fn command_name(command: ShortcutCommand) -> String {
    match serde_json::to_value(command) {
        Ok(Value::String(name)) => name,
        _ => String::new(),
    }
}

impl AppState {
    pub fn is_recording_shortcut(&self) -> bool {
        self.settings_open && self.features.settings.draft.recording.is_some()
    }

    pub(super) fn start_recording(&mut self, target: RecordTarget) {
        let draft = &mut self.features.settings.draft;
        draft.recording = Some(target);
        draft.record_error = None;
    }

    pub(super) fn record_key(
        &mut self,
        key: KeyCode,
        modifiers: Modifiers,
    ) -> Option<BackendEffect> {
        let target = self.features.settings.draft.recording.clone()?;
        if key == KeyCode::Escape && modifiers == Modifiers::default() {
            let draft = &mut self.features.settings.draft;
            draft.recording = None;
            draft.record_error = None;
            return None;
        }
        let (code, text) = key_names(key);
        let press = KeyPress {
            code,
            key: &text,
            meta: modifiers.cmd,
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
        };
        let keys = match record_accelerator(&press, cfg!(target_os = "macos")) {
            RecordedKeys::Pending => return None,
            RecordedKeys::Rejected(reason) => {
                // why: the quick-entry shortcut names Space, its usual key.
                let reason = match target {
                    RecordTarget::QuickEntry => reason.replace("or symbol.", "or Space."),
                    RecordTarget::NewShortcut | RecordTarget::Shortcut(_) => reason.to_string(),
                };
                self.features.settings.draft.record_error = Some(reason);
                return None;
            }
            RecordedKeys::Accelerator(keys) => keys,
        };
        let conflict = match &target {
            RecordTarget::QuickEntry => None,
            RecordTarget::NewShortcut => self.shortcut_conflict(&keys, None),
            RecordTarget::Shortcut(id) => self.shortcut_conflict(&keys, Some(id)),
        };
        if conflict.is_some() {
            self.features.settings.draft.record_error = conflict;
            return None;
        }
        let draft = &mut self.features.settings.draft;
        draft.recording = None;
        draft.record_error = None;
        match target {
            RecordTarget::QuickEntry => {
                return Some(BackendEffect::Native(NativeAction::SetQuickEntry {
                    enabled: None,
                    shortcut: Some(keys),
                }));
            }
            RecordTarget::NewShortcut => {
                if let Some(shortcut) = &mut draft.new_shortcut {
                    shortcut.keys = keys;
                }
            }
            RecordTarget::Shortcut(id) => {
                let known = self.prefs.shortcuts.iter().find(|s| s.id == id);
                if let Some(shortcut) = known.cloned() {
                    let command = match shortcut.action {
                        crate::logic::integrations::shortcuts::ShortcutAction::Command {
                            command,
                        } => command_name(command),
                    };
                    self.save_shortcut(Some(id), &keys, &command, shortcut.enabled);
                }
            }
        }
        None
    }

    pub(super) fn show_shortcut_form(&mut self, show: bool) -> Option<BackendEffect> {
        let draft = &mut self.features.settings.draft;
        draft.recording = show.then_some(RecordTarget::NewShortcut);
        draft.record_error = None;
        draft.new_shortcut = show.then(|| NewShortcut {
            command: ShortcutCommand::ToggleTheme,
            keys: String::new(),
        });
        show.then(|| {
            BackendEffect::Ui(UiCommand::Focus {
                id: "shortcut-new-keys".to_string(),
            })
        })
    }

    pub(super) fn set_shortcut_command(&mut self, command: String) {
        let draft = &mut self.features.settings.draft;
        if let (Some(shortcut), Ok(command)) = (
            &mut draft.new_shortcut,
            serde_json::from_value(Value::from(command)),
        ) {
            shortcut.command = command;
        }
    }

    pub(super) fn save_new_shortcut(&mut self) {
        let draft = &mut self.features.settings.draft;
        draft.record_error = None;
        let Some(shortcut) = draft.new_shortcut.clone() else {
            return;
        };
        if shortcut.keys.is_empty() {
            return;
        }
        let command = command_name(shortcut.command);
        self.save_shortcut(None, &shortcut.keys, &command, true);
        let draft = &mut self.features.settings.draft;
        if draft.record_error.is_none() {
            draft.new_shortcut = None;
        }
    }
}
