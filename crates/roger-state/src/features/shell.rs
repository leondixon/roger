use crate::logic::threads::restart_resume::{
    format_restart_resume_toast, latest_restart_resume, RESUME_TOAST_SETTLE_MS,
};
use crate::{AppState, BackendEffect};

mod lightbox;
pub use lightbox::{Lightbox, Loaded, LIGHTBOX_IMAGE, LIGHTBOX_ZOOM_STEP};
use roger_core::{CanvasMode, InspectorTab, NativeAction, ShellAction, ToastVariant, UiAction};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const TOAST_MS: i64 = 4000;
const TOAST_ACTION_MS: i64 = 6000;
const TOAST_ERROR_MS: i64 = 8000;
const MAX_TOASTS: usize = 3;
const MAX_HISTORY: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Toast {
    pub id: u64,
    pub message: String,
    pub variant: ToastVariant,
    /// Whether an error may start a thread that fixes it.
    pub auto_fix: bool,
    pub action: Option<ToastAction>,
    pub remaining_ms: i64,
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToastAction {
    pub label: String,
    pub action: Box<UiAction>,
}

/// A place the user can go back to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub canvas_mode: CanvasMode,
    pub task_id: Option<String>,
    pub inspector: Option<(String, InspectorTab)>,
    pub artifact_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellState {
    /// Oldest first.
    pub toasts: Vec<Toast>,
    last_toast_id: u64,
    pub search: Option<String>,
    /// `Some(None)` adds a repository.
    pub project_editor: Option<Option<String>>,
    pub lightbox: Option<Lightbox>,
    /// Text of fields that belong to no other part, by field id.
    pub(crate) fields: HashMap<String, String>,
    history: Vec<Location>,
    position: usize,
    /// When to say that threads were resumed, once they have all had time to report.
    resume_notice_at: Option<i64>,
}

impl ShellState {
    pub fn can_go_back(&self) -> bool {
        self.position > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.position + 1 < self.history.len()
    }
}

impl AppState {
    pub(crate) fn apply_shell(&mut self, action: ShellAction) -> Option<BackendEffect> {
        match action {
            ShellAction::DismissToast(id) => self.remove_toast(id),
            ShellAction::RunToastAction(id) => {
                let toasts = &self.features.shell.toasts;
                let action = toasts.iter().find(|toast| toast.id == id)?.action.clone()?;
                self.remove_toast(id);
                return self.apply_action_inner(*action.action);
            }
            ShellAction::HoldToast(id) => self.hold_toast(id, true),
            ShellAction::ReleaseToast(id) => self.hold_toast(id, false),
            ShellAction::OpenSearch => self.features.shell.search = Some(String::new()),
            ShellAction::CloseSearch => self.features.shell.search = None,
            ShellAction::SearchInput(text) => self.features.shell.search = Some(text),
            ShellAction::NavigateBack => {
                if self.features.shell.can_go_back() {
                    self.features.shell.position -= 1;
                    self.go_to_history_position();
                }
            }
            ShellAction::NavigateForward => {
                if self.features.shell.can_go_forward() {
                    self.features.shell.position += 1;
                    self.go_to_history_position();
                }
            }
            ShellAction::OpenProjectEditor(id) => self.features.shell.project_editor = Some(id),
            ShellAction::CloseProjectEditor => self.features.shell.project_editor = None,
            ShellAction::OpenLightbox { images, index } => {
                if let Some(lightbox) = Lightbox::new(images, index) {
                    self.features.shell.lightbox = Some(lightbox);
                }
            }
            ShellAction::CloseLightbox => self.features.shell.lightbox = None,
            action @ (ShellAction::LightboxStep(_)
            | ShellAction::LightboxZoomBy(_)
            | ShellAction::LightboxZoomScale(_)
            | ShellAction::LightboxFit
            | ShellAction::LightboxActualSize
            | ShellAction::LightboxMeasured { .. }) => {
                self.features.shell.lightbox.as_mut()?.apply(action);
            }
            ShellAction::ClearField(id) => {
                self.features.shell.fields.remove(&id);
            }
            ShellAction::OpenChatTarget(chat_id) => {
                if self.task_by_id(&chat_id).is_some() {
                    return self.apply_action_inner(UiAction::OpenInspector {
                        task_id: chat_id,
                        tab: InspectorTab::Activity,
                    });
                }
                if self.standalone_chats.iter().any(|chat| chat.id == chat_id) {
                    self.features.chats.standalone_open = true;
                    return self.apply_action_inner(UiAction::SelectStandaloneChat(chat_id));
                }
            }
            ShellAction::Reload => {
                return self
                    .connection
                    .is_live()
                    .then_some(BackendEffect::RefreshBootstrap)
            }
        }
        None
    }

    // --- Toasts ---

    pub(crate) fn push_toast(
        &mut self,
        message: impl Into<String>,
        variant: ToastVariant,
        auto_fix: bool,
        action: Option<ToastAction>,
    ) {
        let message = message.into();
        let shell = &mut self.features.shell;
        shell.toasts.retain(|toast| toast.message != message);
        shell.last_toast_id += 1;
        let remaining_ms = match (variant, &action) {
            (ToastVariant::Error, _) => TOAST_ERROR_MS,
            (_, Some(_)) => TOAST_ACTION_MS,
            _ => TOAST_MS,
        };
        shell.toasts.push(Toast {
            id: shell.last_toast_id,
            message,
            variant,
            auto_fix,
            action,
            remaining_ms,
            held: false,
        });
        if shell.toasts.len() > MAX_TOASTS {
            shell.toasts.remove(0);
        }
        self.show_newest_toast();
        self.bump_rev();
    }

    pub(crate) fn announce_saved(&mut self, path: String) {
        let name = std::path::Path::new(&path).file_name();
        let message = format!(
            "Saved {}",
            name.map_or(path.as_str().into(), std::ffi::OsStr::to_string_lossy)
        );
        let reveal = ToastAction {
            label: "Show in Finder".into(),
            action: Box::new(UiAction::Native(NativeAction::RevealInFinder(path))),
        };
        self.push_toast(message, ToastVariant::Success, false, Some(reveal));
    }

    fn remove_toast(&mut self, id: u64) {
        self.features.shell.toasts.retain(|toast| toast.id != id);
        self.show_newest_toast();
    }

    fn hold_toast(&mut self, id: u64, held: bool) {
        for toast in &mut self.features.shell.toasts {
            if toast.id == id {
                toast.held = held;
            }
        }
    }

    pub(crate) fn show_newest_toast(&mut self) {
        let newest = self.features.shell.toasts.last();
        self.status_toast = newest.map(|toast| toast.message.clone());
        self.status_toast_variant = newest.map_or(ToastVariant::Info, |toast| toast.variant);
        self.status_toast_auto_fix = newest.is_none_or(|toast| toast.auto_fix);
    }

    /// Returns whether a toast went away.
    pub(crate) fn expire_toasts(&mut self, elapsed_ms: i64) -> bool {
        let toasts = &mut self.features.shell.toasts;
        let before = toasts.len();
        for toast in toasts.iter_mut().filter(|toast| !toast.held) {
            toast.remaining_ms -= elapsed_ms;
        }
        toasts.retain(|toast| toast.remaining_ms > 0);
        let expired = toasts.len() != before;
        if expired {
            self.show_newest_toast();
        }
        expired
    }

    pub(crate) fn notice_restart_resume(&mut self) {
        let Some(resume) = latest_restart_resume(&self.tasks) else {
            return;
        };
        if self.prefs.last_announced_resume.as_deref() != Some(resume.at) {
            let due = self.now_ms + RESUME_TOAST_SETTLE_MS;
            self.features.shell.resume_notice_at.get_or_insert(due);
        }
    }

    pub(crate) fn announce_restart_resume(&mut self) -> bool {
        let shell = &mut self.features.shell;
        if shell.resume_notice_at.is_none_or(|due| self.now_ms < due) {
            return false;
        }
        shell.resume_notice_at = None;
        let Some(resume) = latest_restart_resume(&self.tasks) else {
            return false;
        };
        let (at, message) = (
            resume.at.to_string(),
            format_restart_resume_toast(resume.count),
        );
        self.edit_prefs(|prefs| prefs.last_announced_resume = Some(at));
        self.set_info_toast(message);
        true
    }

    // --- Back and forward ---

    fn location(&self) -> Location {
        Location {
            canvas_mode: self.canvas_mode,
            task_id: self.selected_task_id.clone(),
            inspector: self
                .inspector_task_id
                .clone()
                .map(|task_id| (task_id, self.inspector_tab)),
            artifact_id: self.features.artifacts.open.clone(),
        }
    }

    pub(crate) fn record_location(&mut self) {
        let here = self.location();
        let shell = &mut self.features.shell;
        if shell.history.get(shell.position) == Some(&here) {
            return;
        }
        shell.history.truncate(shell.position + 1);
        shell.history.push(here);
        if shell.history.len() > MAX_HISTORY {
            shell.history.remove(0);
        }
        shell.position = shell.history.len() - 1;
    }

    fn go_to_history_position(&mut self) {
        let shell = &self.features.shell;
        let Some(location) = shell.history.get(shell.position).cloned() else {
            return;
        };
        self.canvas_mode = location.canvas_mode;
        if let Some(task_id) = location.task_id.filter(|id| self.task_by_id(id).is_some()) {
            let cards = self.deck_cards();
            if let Some(index) = cards.iter().position(|card| card.task_id == task_id) {
                self.selected_deck_index = index;
            }
            self.selected_task_id = Some(task_id);
        }
        match location.inspector {
            Some((task_id, tab)) if self.task_by_id(&task_id).is_some() => {
                self.inspector_task_id = Some(task_id);
                self.inspector_tab = tab;
            }
            _ => self.inspector_task_id = None,
        }
        self.features.artifacts.open = location.artifact_id;
        let here = self.location();
        let shell = &mut self.features.shell;
        shell.history[shell.position] = here;
    }
}
