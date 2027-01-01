use crate::logic::integrations::engine_setup::needs_setup;
use crate::logic::integrations::error_reporter::ErrorReporter;
use crate::logic::threads::navigation_history::{NavDedup, NavDirection, NavHistory};
use crate::logic::threads::restart_resume::{
    format_restart_resume_toast, latest_restart_resume, RESUME_TOAST_SETTLE_MS,
};
use crate::{AppState, BackendEffect};

mod api_keys;
mod backend_stopped;
mod catch_up;
mod commands;
mod connection;
mod history;
mod keys;
mod lightbox;
mod loads;
mod project_form;
mod quick;
mod reporter;
mod restart;
mod search;
mod trust;
mod updates;
pub use api_keys::{ApiKeyDialog, ApiKeys, API_KEY_FIELD, API_KEY_NAME, API_KEY_VALUE};
pub use connection::FirstLoad;
pub use keys::KeyContext;
pub use lightbox::{Lightbox, Loaded, LIGHTBOX_IMAGE, LIGHTBOX_ZOOM_STEP};
pub use project_form::{
    run_field, BehindOriginPill, ProjectForm, ProjectValues, RunCommandDraft, RunPart,
    MAX_RUN_COMMANDS, PROJECT_DESCRIPTION, PROJECT_FIELD, PROJECT_NAME, PROJECT_ORIGIN_URL,
    PROJECT_PATH, PROJECT_PREFIX, PROJECT_TEAMS,
};
pub use quick::{QuickEntry, QuickMessage};
pub use reporter::InlineAlert;
pub use restart::RestartState;
use roger_core::{CompactTab, NativeAction, SetupStep, ShellAction, ToastVariant, UiAction};
pub use search::{search_hit_id, Search, SearchGroup, SearchHit, ThreadPreview};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
pub use trust::TrustPrompt;
pub use updates::{
    AppUpdatePill, WorkerAlertSeverity, WorkerMismatchAlert, WORKER_ALERT_AUTO_MINIMIZE_MS,
};

const TOAST_MS: i64 = 4000;
const TOAST_ACTION_MS: i64 = 6000;
const TOAST_ERROR_MS: i64 = 8000;
const MAX_TOASTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Toast {
    pub id: u64,
    pub message: String,
    pub variant: ToastVariant,
    pub auto_fix: bool,
    pub action: Option<ToastAction>,
    pub remaining_ms: i64,
    pub held: bool,
}

pub fn toast_test_id(id: u64) -> String {
    format!("toast-{id}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToastAction {
    pub label: String,
    pub action: Box<UiAction>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellState {
    pub toasts: Vec<Toast>,
    last_toast_id: u64,
    #[serde(skip)]
    pub search: Option<Search>,
    pub project_editor: Option<Option<String>>,
    pub project_form: ProjectForm,
    #[serde(skip)]
    pub api_keys: ApiKeys,
    pub quick: QuickEntry,
    pub trust: TrustPrompt,
    pub lightbox: Option<Lightbox>,
    pub compact_tab: CompactTab,
    #[serde(skip)]
    pub new_thread_open: bool,
    #[serde(skip)]
    pub new_thread_options_open: bool,
    #[serde(skip)]
    pub(crate) new_thread_sent: bool,
    pub(crate) fields: HashMap<String, String>,
    history: NavHistory,
    nav_dedup: NavDedup,
    #[serde(skip)]
    reporter: ErrorReporter,
    #[serde(skip)]
    seen_alerts: BTreeSet<InlineAlert>,
    #[serde(skip)]
    load: connection::Load,
    #[serde(skip)]
    pub(crate) loads: loads::Loads,
    #[serde(skip)]
    backend_stopped: Option<String>,
    #[serde(skip)]
    worker_alert: updates::WorkerAlertTray,
    /// why: waits until every resumed thread has had time to report.
    resume_notice_at: Option<i64>,
    #[serde(skip)]
    pub(crate) recent_events: Vec<roger_protocol::OrchEventRecord>,
    #[serde(skip)]
    pub(crate) catch_up_pending: bool,
    #[serde(skip)]
    pub(crate) catch_up_checked: bool,
    #[serde(skip)]
    pub(crate) last_touch_ms: i64,
}

impl AppState {
    pub(crate) fn apply_shell(&mut self, action: ShellAction) -> Option<BackendEffect> {
        match action {
            ShellAction::SetCompactTab(tab) => self.set_compact_tab(tab),
            ShellAction::RestartBackend => return self.restart_backend(),
            ShellAction::OpenNewThread => return self.open_new_thread(),
            ShellAction::CloseNewThread => self.close_new_thread(),
            ShellAction::ToggleNewThreadOptions => {
                let shell = &mut self.features.shell;
                shell.new_thread_options_open = !shell.new_thread_options_open;
            }
            ShellAction::DismissToast(id) => self.remove_toast(id),
            ShellAction::RunToastAction(id) => {
                let toasts = &self.features.shell.toasts;
                let action = toasts.iter().find(|toast| toast.id == id)?.action.clone()?;
                self.remove_toast(id);
                return self.apply_action_inner(*action.action);
            }
            ShellAction::HoldToast(id) => self.hold_toast(id, true),
            ShellAction::ReleaseToast(id) => self.hold_toast(id, false),
            ShellAction::MinimizeWorkerAlert => self.minimize_worker_alert(),
            ShellAction::ExpandWorkerAlert => self.expand_worker_alert(),
            ShellAction::HoldWorkerAlert => self.hold_worker_alert(true),
            ShellAction::ReleaseWorkerAlert => self.hold_worker_alert(false),
            ShellAction::Run(command) => return self.run_command(command),
            ShellAction::OpenSearch => self.open_search(),
            ShellAction::CloseSearch => self.features.shell.search = None,
            ShellAction::SearchFilter(filter) => self.set_search_filter(filter),
            ShellAction::SearchCycleFilter => self.cycle_search_filter(),
            ShellAction::SearchMove(step) => self.move_search_highlight(step),
            ShellAction::SearchJump { last } => self.jump_search_highlight(last),
            ShellAction::SearchHighlight(index) => self.highlight_search(index),
            ShellAction::SearchChoose(target) => return self.choose_search(target),
            ShellAction::SearchSubmit => {
                let target = self.features.shell.search.as_ref()?.highlighted()?;
                return self.choose_search(target.target.clone());
            }
            ShellAction::NavigateBack => return self.navigate(NavDirection::Back),
            ShellAction::NavigateForward => return self.navigate(NavDirection::Forward),
            ShellAction::OpenProjectEditor(id) => self.open_project_form(id),
            ShellAction::CloseProjectEditor => self.close_project_form(),
            ShellAction::Project(action) => return self.apply_project_form(action),
            ShellAction::ApiKey(action) => return self.apply_api_key(action),
            ShellAction::QuickPicker => {
                let quick = &mut self.features.shell.quick;
                quick.picking = !quick.picking && !quick.sending;
            }
            ShellAction::QuickRepository(project) => {
                self.selected_project = project;
                self.features.shell.quick.picking = false;
            }
            ShellAction::DecideTrust { root, trusted } => return self.decide_trust(&root, trusted),
            ShellAction::RunAppUpdate => return self.run_app_update(),
            ShellAction::UpdateAgents => return self.update_agents(),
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
                    return self.open_thread_card(chat_id);
                }
                if self.standalone_chats.iter().any(|chat| chat.id == chat_id) {
                    self.apply_action_inner(UiAction::SelectStandaloneChat(chat_id));
                    self.show_chat_conversation();
                }
            }
            ShellAction::Reload => {
                self.retry_load();
                return self
                    .connection
                    .is_live()
                    .then_some(BackendEffect::Reconnect);
            }
            ShellAction::Refresh => return self.refresh(),
        }
        None
    }

    pub(crate) fn close_shell_layer(&mut self) -> bool {
        let shell = &mut self.features.shell;
        if shell.lightbox.take().is_some() || shell.search.take().is_some() {
            return true;
        }
        if self.dismiss_api_key_dialog() {
            return true;
        }
        // why: Settings opened from the project editor is drawn above it, so it closes first.
        let editing = self.features.shell.project_editor.is_some() && !self.settings_open;
        if editing {
            self.close_project_form();
        }
        editing
    }

    pub(crate) fn push_toast(
        &mut self,
        message: impl Into<String>,
        variant: ToastVariant,
        auto_fix: bool,
        action: Option<ToastAction>,
    ) {
        if self.features.shell.loads.is_replaying() {
            return;
        }
        let message = message.into();
        let (mut auto_fix, mut action) = (auto_fix, action);
        if variant == ToastVariant::Error && needs_setup(&message) {
            auto_fix = false;
            action = Some(ToastAction {
                label: "Open setup".into(),
                action: Box::new(UiAction::OpenSetup(SetupStep::default())),
            });
        }
        if variant == ToastVariant::Error && auto_fix {
            self.report_toast(&message);
        }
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

    // why: views cannot ask to be told about hovering, so the window asks after each input.
    pub fn hover_actions(&mut self, hovered: Option<&str>, focused: Option<&str>) -> Vec<UiAction> {
        let mut actions = self.toast_holds([hovered, focused]);
        if let Some(action) = self.worker_alert_hold_action([hovered, focused]) {
            actions.push(action);
        }
        actions.extend(self.search_pointer_moved(hovered));
        actions
    }

    fn toast_holds(&self, under: [Option<&str>; 2]) -> Vec<UiAction> {
        let is_on = |toast: &Toast| {
            let id = toast_test_id(toast.id);
            under.iter().flatten().any(|element| {
                element
                    .strip_prefix(id.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
        };
        self.features
            .shell
            .toasts
            .iter()
            .filter_map(|toast| match (is_on(toast), toast.held) {
                (true, false) => Some(ShellAction::HoldToast(toast.id).into()),
                (false, true) => Some(ShellAction::ReleaseToast(toast.id).into()),
                _ => None,
            })
            .collect()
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
}
