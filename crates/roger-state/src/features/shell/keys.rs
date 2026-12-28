use crate::logic::integrations::shortcuts::{
    matches_accelerator, KeyPress, ShortcutAction, ShortcutCommand, BUILTIN_SHORTCUTS,
};
use crate::AppState;
use roger_core::{
    ArtifactZoom, ArtifactsAction, FilesAction, FrameOutput, ImageZoom, InspectorTab, NativeAction,
    ShellAction, ShellCommand, UiAction, UiCommand,
};

use super::LIGHTBOX_ZOOM_STEP;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyContext {
    pub editing: bool,
    pub in_launcher: bool,
    pub held: bool,
    pub attach: Option<UiAction>,
    pub passage: Vec<(&'static str, UiAction)>,
}

const PASSAGE_KEYS: [(&str, &str); 4] = [
    ("KeyQ", "selection-quote"),
    ("KeyS", "selection-side-chat"),
    ("KeyL", "selection-to-launcher"),
    ("KeyD", "selection-define"),
];

impl KeyContext {
    pub fn new(frame: &FrameOutput, focused: Option<&str>) -> Self {
        Self {
            editing: focused.is_some_and(|id| frame.interaction.editor(id).is_some()),
            in_launcher: focused == Some("launcher-input"),
            held: false,
            passage: PASSAGE_KEYS
                .iter()
                .filter_map(|(code, button)| {
                    let action = frame.action_for_test_id(button)?;
                    Some((*code, action.clone()))
                })
                .collect(),
            // why: each composer names its attach button after its field, and the button already
            // knows which draft the files belong to.
            attach: focused.and_then(|id| {
                let composer = id.strip_suffix("-input").unwrap_or(id);
                frame
                    .action_for_test_id(&format!("{composer}-attach"))
                    .cloned()
            }),
        }
    }
}

fn command_for(command: ShortcutCommand) -> ShellCommand {
    match command {
        ShortcutCommand::NewChat => ShellCommand::NewRequest,
        ShortcutCommand::Search => ShellCommand::Search,
        ShortcutCommand::TogglePanel => ShellCommand::ToggleThreads,
        ShortcutCommand::ToggleLinearPane => ShellCommand::ToggleLinear,
        ShortcutCommand::ToggleTheme => ShellCommand::ToggleTheme,
        ShortcutCommand::TogglePerformance => ShellCommand::TogglePerformance,
        ShortcutCommand::StopGeneration => ShellCommand::StopReply,
        ShortcutCommand::Settings => ShellCommand::Settings,
    }
}

// why: the selection lives in the toolkit, so the toolbar on screen says what these keys do.
fn passage_key(press: &KeyPress, context: &KeyContext) -> Option<UiAction> {
    if context.passage.is_empty() {
        return None;
    }
    if press.alt && !press.meta && !press.ctrl && press.code == "ArrowDown" {
        let id = "selection-quote".to_string();
        return Some(UiAction::Ui(UiCommand::Focus { id }));
    }
    if !(press.meta || press.ctrl) || !press.shift || press.alt {
        return None;
    }
    let mut actions = context.passage.iter();
    let (_, action) = actions.find(|(code, _)| *code == press.code)?;
    Some(action.clone())
}

impl AppState {
    // why: the user's own shortcuts come before the built-in ones, except over a dialog.
    pub fn key_action(&self, press: &KeyPress, context: KeyContext) -> Option<UiAction> {
        if self.is_recording_shortcut() {
            return None;
        }
        let primary = press.meta || press.ctrl;
        let bare = !primary && !press.alt && !press.shift;
        if let Some(action) = passage_key(press, &context) {
            return Some(action);
        }
        if let Some(action) = self.dialog_key_action(press, bare) {
            return Some(action);
        }
        let dialog = self.has_shell_dialog();
        let own = self
            .prefs
            .shortcuts
            .iter()
            .filter(|binding| binding.enabled && !dialog && !self.inspector_open())
            .find(|binding| matches_accelerator(press, &binding.keys, cfg!(target_os = "macos")))
            .map(|binding| {
                let ShortcutAction::Command { command } = binding.action;
                command
            });
        let command = own.or_else(|| {
            BUILTIN_SHORTCUTS
                .iter()
                .find(|builtin| matches_accelerator(press, builtin.keys, cfg!(target_os = "macos")))
                .map(|builtin| builtin.command)
        });
        if let Some(command) = command {
            return Some(ShellAction::Run(command_for(command)).into());
        }
        if let Some(attach) = context.attach.filter(|_| {
            primary && !press.alt && !press.shift && (press.code == "KeyU" || press.key == "u")
        }) {
            // why: a dialog may hold a composer of its own, but never the one behind it.
            return Some(attach);
        }
        if dialog {
            return None;
        }
        if primary && !press.alt && (press.code == "KeyS" || matches!(press.key, "s" | "S")) {
            return self.artifact_save_shortcut();
        }
        if self.inspector_open()
            && self.inspector_tab == InspectorTab::Artifacts
            && self.features.inspector.open_file.is_none()
            && !context.editing
            && !primary
            && !press.alt
        {
            let image = self.shown_image_source().is_some();
            match press.key {
                "+" | "=" => {
                    return Some(if image {
                        FilesAction::Zoom(ImageZoom::In).into()
                    } else {
                        ArtifactsAction::Zoom(ArtifactZoom::In).into()
                    });
                }
                "-" => {
                    return Some(if image {
                        FilesAction::Zoom(ImageZoom::Out).into()
                    } else {
                        ArtifactsAction::Zoom(ArtifactZoom::Out).into()
                    });
                }
                "0" => {
                    return Some(if image {
                        FilesAction::Zoom(ImageZoom::Actual).into()
                    } else {
                        ArtifactsAction::Zoom(ArtifactZoom::Reset).into()
                    });
                }
                _ => {}
            }
        }
        let back = |key: &str| key == "ArrowLeft" || key == "BracketLeft" || key == "[";
        let forward = |key: &str| key == "ArrowRight" || key == "BracketRight" || key == "]";
        let bracket = press.meta && !press.alt && !press.shift && !press.ctrl;
        let arrow = press.alt && !primary && !press.shift && !context.editing;
        let is_bracket =
            matches!(press.code, "BracketLeft" | "BracketRight") || matches!(press.key, "[" | "]");
        let is_arrow = matches!(press.code, "ArrowLeft" | "ArrowRight");
        if (bracket && is_bracket) || (arrow && is_arrow) {
            if back(press.code) || back(press.key) {
                return Some(ShellAction::NavigateBack.into());
            }
            if forward(press.code) || forward(press.key) {
                return Some(ShellAction::NavigateForward.into());
            }
        }
        let covered = self.inspector_open()
            || self.paused_card_task().is_some()
            || self.linear_pane_open
            || self.canvas_mode != roger_core::CanvasMode::Cards;
        if covered {
            return None;
        }
        let plain_cmd = primary && !press.alt && !press.shift;
        if plain_cmd && !context.in_launcher && !context.held {
            match (press.code, press.key) {
                ("Digit1", _) | (_, "1") => return self.card_primary_action(),
                ("Digit2", _) | (_, "2") => return self.card_secondary_action(),
                _ => {}
            }
        }
        if bare && !context.editing {
            match press.code {
                "ArrowLeft" => return Some(UiAction::PrevDeckCard),
                "ArrowRight" => return Some(UiAction::NextDeckCard),
                _ => {}
            }
        }
        None
    }

    fn dialog_key_action(&self, press: &KeyPress, bare: bool) -> Option<UiAction> {
        let shell = &self.features.shell;
        let primary = press.meta || press.ctrl;
        let action = if let Some(lightbox) = &shell.lightbox {
            if primary && !press.shift && !press.alt && press.code == "KeyC" {
                let url = lightbox.current().url.clone();
                return Some(UiAction::Native(NativeAction::CopyImage { url }));
            }
            if primary || press.alt {
                return None;
            }
            match (press.code, press.key) {
                ("ArrowLeft", _) => ShellAction::LightboxStep(-1),
                ("ArrowRight", _) => ShellAction::LightboxStep(1),
                (_, "+" | "=") => ShellAction::LightboxZoomBy(LIGHTBOX_ZOOM_STEP),
                (_, "-") => ShellAction::LightboxZoomBy(-LIGHTBOX_ZOOM_STEP),
                (_, "0") => ShellAction::LightboxFit,
                (_, "1") => ShellAction::LightboxActualSize,
                _ => return None,
            }
        } else if shell.search.is_some() {
            match press.code {
                "ArrowUp" if bare => ShellAction::SearchMove(-1),
                "ArrowDown" if bare => ShellAction::SearchMove(1),
                "Tab" if bare => ShellAction::SearchCycleFilter,
                "Home" if primary => ShellAction::SearchJump { last: false },
                "End" if primary => ShellAction::SearchJump { last: true },
                _ => return None,
            }
        } else {
            return None;
        };
        Some(action.into())
    }
}
