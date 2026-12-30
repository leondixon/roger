//! why: sessions never call the system: they queue a [`NativeRequest`], get a [`NativeEvent`].

mod actions;
mod capture;
mod headless;
mod menu;
mod quick_entry;
mod restart;
mod safe_point;
mod session;
mod updates;

pub use headless::HeadlessOptions;
pub(super) use quick_entry::quick_entry_request;

use super::hub::{HubManager, HubMessage};
use super::prefs::SharedPrefs;
use super::{
    AppUserEvent, Correction, GuiLaunchOptions, LayoutCause, Offscreen, RogerAppHandler,
};
use crate::instance::InstanceLock;
use crate::backend::{BackendEvent, BackendHandle};
use crate::hot_loader::HotViewEngine;
use anyhow::{bail, Context, Result};
use headless::PendingStep;
use menu::{
    can_edit, context_target, edit_command, is_editor_hit, recorded_key, ui_actions, APP_COMMANDS,
};
use roger_core::{
    AppUpdateStatus, Color, InputEvent, NativeAction, NativeEvent, Point, Rect, ShellAction, Size,
    TextInputTarget, UiAction, UiCommand, ViewMode, WebEvent, WebEventKind,
};
use roger_gpu::{wgpu, OffscreenRenderer};
use roger_kit::editor::EditCommand;
use roger_kit::EditState;
use roger_shell::clipboard::write_image;
use roger_shell::dialogs::{
    pick_directory, pick_files, pick_save_path, show_message, MessageBox, SaveSuggestion,
};
use roger_shell::files::{describe_picked_file, prune_dev_captures, BackendFile};
use roger_shell::hub_token::hub_token_store;
use roger_shell::legacy_keychain::legacy_hub_token;
use roger_shell::menu::{
    application_menu, context_menu, show_context_menu, AppMenu, AppMenuOptions, MenuCommand,
    KEYBOARD_SHORTCUTS,
};
use roger_shell::notifications::{Notification, Notifier};
use roger_shell::opener::{open_external, open_path, reveal_in_finder};
use roger_shell::spelling;
use roger_shell::quick_entry::{
    validate_quick_entry_text, Hide, QuickEntryShortcut, QuickEntryVisibility,
};
use roger_shell::updater::Updater;
use roger_shell::web::{WebBackend, WebHost};
use roger_shell::window_state::WindowState;
use roger_shell::{
    focus_macos_application, hide_macos_application, place_quick_entry_window, set_macos_dock_icon,
    toggle_macos_fullscreen, DockClicks, Swipes,
};
use roger_state::features::shell::QuickMessage;
use roger_state::{AppState, BackendClient, ChatNotification, HubEffect};
use roger_test::TestStep;
use roger_tokens::TokenStore;
use session::picked_events;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

const SAVE_WINDOW_DELAY: Duration = Duration::from_millis(250);
const PERF_INTERVAL: Duration = Duration::from_secs(1);
const NOTIFICATION_TARGET_WAIT: Duration = Duration::from_secs(10);
const STEP_RETRY: Duration = Duration::from_millis(50);
const WINDOW_OFFSET: f64 = 24.0;
const MAX_WINDOW_OFFSET: f64 = 120.0;
const ZOOM_STEP: f32 = 1.095_445_1;
const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SessionId(u64);

pub struct NativeOptions {
    /// why: without it nothing is stored and no global shortcut is set.
    pub data_dir: Option<PathBuf>,
    pub instance: Option<InstanceLock>,
    pub open_views: Box<dyn Fn() -> (TokenStore, HotViewEngine)>,
    pub headless: Option<HeadlessOptions>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum NativeRequest {
    Action(NativeAction),
    Notify(ChatNotification),
    ToggleQuickEntry,
    HideQuickEntry,
    ContextMenu,
    SubmitQuickEntry(QuickMessage),
    SavePrefs,
    Hub(HubEffect),
    Close,
}

#[derive(Debug)]
pub(super) enum NativeAppEvent {
    Session(SessionId, NativeEvent),
    Menu(MenuCommand),
    ContextMenu(SessionId, MenuCommand, Option<String>),
    ContextMenuClosed,
    ToggleQuickEntry,
    DockClicked,
    Swiped(ShellAction),
    OpenedAgain,
    NotificationClicked(Option<String>),
    AppUpdate(AppUpdateStatus),
    UpdateChecked(AppUpdateStatus),
    UpdateDialogAnswered(NativeAction),
    Hub(HubMessage),
    Step(Result<Option<TestStep>>),
    ImageFetched {
        session: SessionId,
        bytes: Vec<u8>,
    },
    FileFetched {
        session: SessionId,
        filename: String,
        bytes: Vec<u8>,
    },
    WebSnapshotReady {
        shot_id: u64,
        index: usize,
        png: Result<Vec<u8>>,
    },
    RecordingFinished {
        session: SessionId,
        result: Result<PathBuf>,
    },
}

fn send(proxy: &EventLoopProxy<AppUserEvent>, event: NativeAppEvent) {
    // why: sending fails only once the event loop has ended, when nobody waits for the event.
    let _ = proxy.send_event(AppUserEvent::Native(event));
}

struct Template {
    state: AppState,
    live_client: Option<BackendClient>,
    read_only: bool,
    fps_override: Option<f32>,
}

struct NativeApp {
    proxy: EventLoopProxy<AppUserEvent>,
    native: NativeOptions,
    template: Template,
    prefs: SharedPrefs,
    first: Option<GuiLaunchOptions>,
    backend: Option<Rc<BackendHandle>>,
    sessions: BTreeMap<SessionId, RogerAppHandler>,
    next_id: u64,
    main: Option<SessionId>,
    quick: Option<SessionId>,
    quick_visibility: QuickEntryVisibility,
    quick_shortcut: Option<QuickEntryShortcut>,
    quick_submits: VecDeque<(QuickMessage, Instant)>,
    notification_target: Option<(String, Instant)>,
    notifier: Option<Notifier>,
    updater: Updater,
    menu: Option<AppMenu>,
    dock_clicks: Option<DockClicks>,
    swipes: Option<Swipes>,
    save_window_at: Option<Instant>,
    window_state: Option<WindowState>,
    perf_watcher: Option<(SessionId, Instant)>,
    hub: HubManager,
    runtime: Runtime,
    /// why: the backend is then kept for the next run of the app.
    is_restarting: bool,
    apply_pending: bool,
    context_menu_open: bool,
    last_waiting_reason: Option<String>,
    safe_point_deadline: Option<Instant>,
    restart: restart::Restart,
    step: Option<PendingStep>,
    next_step: Option<std::sync::mpsc::Sender<()>>,
    failure: Option<anyhow::Error>,
    next_shot_id: u64,
    pending_screenshot: Option<capture::PendingScreenshot>,
    recording: Option<capture::ActiveRecording>,
    encoding_capture: bool,
}

pub(super) fn run(opts: GuiLaunchOptions, native: NativeOptions) -> Result<()> {
    let mut builder = EventLoop::<AppUserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_default_menu(false);
        if native.headless.is_some() {
            builder.with_activation_policy(ActivationPolicy::Prohibited);
            builder.with_activate_ignoring_other_apps(false);
        } else if !restart::Restart::should_activate_on_launch(opts.backend.as_deref()) {
            builder.with_activate_ignoring_other_apps(false);
        }
    }
    let event_loop = builder.build()?;
    let mut app = NativeApp::new(opts, native, event_loop.create_proxy())?;
    event_loop.run_app(&mut app)?;
    if let Some(failure) = app.failure {
        return Err(failure);
    }
    let carried = app.restart.carried_out.take();
    match app.backend {
        Some(backend) => backend.restart_app(carried),
        None => Ok(()),
    }
}

impl NativeApp {
    fn new(
        opts: GuiLaunchOptions,
        native: NativeOptions,
        proxy: EventLoopProxy<AppUserEvent>,
    ) -> Result<Self> {
        let status_proxy = proxy.clone();
        let updater = Updater::from_environment(env!("CARGO_PKG_VERSION"), move |status| {
            send(&status_proxy, NativeAppEvent::AppUpdate(status));
        })?;
        let (data_dir, headless) = (native.data_dir.as_deref(), native.headless.is_some());
        let hub = HubManager::new(
            hub_token_store(data_dir, headless),
            legacy_hub_token(data_dir, headless),
            opts.live_client.clone(),
        );
        Ok(Self {
            // why: an unattended run must not import or change the user's saved approvals.
            prefs: SharedPrefs::open(
                native.data_dir.as_deref(),
                opts.read_only
                    || (native.headless.is_some() && std::env::var_os("ROGER_DATA_DIR").is_none()),
            ),
            template: Template {
                state: opts.state.clone(),
                live_client: opts.live_client.clone(),
                read_only: opts.read_only,
                fps_override: opts.fps_override,
            },
            backend: opts.backend.clone(),
            restart: restart::Restart::from_backend(opts.backend.as_deref()),
            first: Some(opts),
            native,
            sessions: BTreeMap::new(),
            next_id: 0,
            main: None,
            quick: None,
            quick_visibility: QuickEntryVisibility::default(),
            quick_shortcut: None,
            quick_submits: VecDeque::new(),
            notification_target: None,
            notifier: None,
            updater,
            menu: None,
            dock_clicks: None,
            swipes: None,
            save_window_at: None,
            window_state: None,
            perf_watcher: None,
            hub,
            runtime: Runtime::new().context("failed to start the runtime for native work")?,
            proxy,
            is_restarting: false,
            apply_pending: false,
            context_menu_open: false,
            last_waiting_reason: None,
            safe_point_deadline: None,
            step: None,
            next_step: None,
            failure: None,
            next_shot_id: 0,
            pending_screenshot: None,
            recording: None,
            encoding_capture: false,
        })
    }

    fn hub_sender(&self) -> std::sync::Arc<dyn Fn(HubMessage) + Send + Sync> {
        let proxy = self.proxy.clone();
        std::sync::Arc::new(move |message| send(&proxy, NativeAppEvent::Hub(message)))
    }

    fn start(&mut self) -> Result<()> {
        if let Some(backend) = self.backend.as_ref().filter(|b| b.is_dev()) {
            if std::env::var_os("ROGER_DEV_AUTO_SYNC").is_none() {
                backend.set_auto_sync(self.prefs.prefs.dev_auto_sync_enabled());
            }
        }
        if !self.template.state.connection.is_demo() {
            let sender = self.hub_sender();
            self.hub
                .start_from_prefs(&self.runtime, &self.prefs.prefs.hub, sender);
        }
        if let Some(headless) = &self.native.headless {
            if headless.reads_steps {
                self.next_step = Some(headless::read_steps(self.proxy.clone()));
                self.ask_for_step();
            }
            return Ok(());
        }
        if let Some(lock) = &self.native.instance {
            let proxy = self.proxy.clone();
            lock.on_show_request(move || send(&proxy, NativeAppEvent::OpenedAgain))?;
        }
        let options = AppMenuOptions {
            can_update: self.updater.status().enabled,
            is_dev: std::env::var("ROGER_DEV").is_ok_and(|v| v == "1"),
        };
        if options.is_dev || self.template.state.is_dev_mode() {
            prune_dev_captures(Duration::from_secs(24 * 3600));
        }
        let menus = application_menu(options, |command| APP_COMMANDS.contains(&command))?;
        self.menu = Some(AppMenu::install(&menus, self.sender(NativeAppEvent::Menu))?);
        set_macos_dock_icon()?;
        self.dock_clicks = Some(DockClicks::watch(
            self.signal(|| NativeAppEvent::DockClicked),
        )?);
        self.swipes = Some(Swipes::watch(self.sender(NativeAppEvent::Swiped))?);
        let proxy = self.proxy.clone();
        match Notifier::new(move |chat| send(&proxy, NativeAppEvent::NotificationClicked(chat))) {
            Ok(notifier) => self.notifier = Some(notifier),
            Err(error) => tracing::info!("{error:#}"),
        }
        if let Some(dir) = &self.native.data_dir {
            let on_press = self.signal(|| NativeAppEvent::ToggleQuickEntry);
            self.quick_shortcut = Some(QuickEntryShortcut::load(dir, on_press)?);
        }
        updates::schedule_checks(&self.runtime, &self.updater);
        Ok(())
    }

    fn sender<T: 'static>(&self, event: fn(T) -> NativeAppEvent) -> impl Fn(T) + 'static {
        let proxy = self.proxy.clone();
        move |value| send(&proxy, event(value))
    }

    fn signal(&self, event: fn() -> NativeAppEvent) -> impl Fn() + 'static {
        let proxy = self.proxy.clone();
        move || send(&proxy, event())
    }

    fn next_session_id(&mut self) -> SessionId {
        self.next_id += 1;
        SessionId(self.next_id)
    }

    fn session(&mut self, id: SessionId) -> Result<&mut RogerAppHandler> {
        self.sessions
            .get_mut(&id)
            .context("that window is already closed")
    }

    fn open_main_window(&mut self, event_loop: &ActiveEventLoop) -> SessionId {
        let geometry = self.restart.first_window_geometry();
        let activate = self.restart.was_app_focused();
        self.open_main_window_with_geometry(event_loop, geometry.as_ref(), activate)
    }

    fn open_main_window_with_geometry(
        &mut self,
        event_loop: &ActiveEventLoop,
        geometry: Option<&restart::WindowSnapshot>,
        activate: bool,
    ) -> SessionId {
        let id = self.next_session_id();
        let opts = self.first.take().unwrap_or_else(|| {
            let (tokens, views) = (self.native.open_views)();
            GuiLaunchOptions {
                state: self.template.state.clone(),
                tokens,
                views,
                live_client: self.template.live_client.clone(),
                backend: self.backend.clone(),
                read_only: self.template.read_only,
                fps_override: self.template.fps_override,
            }
        });
        let mut session = RogerAppHandler::new(id, opts, self.proxy.clone());
        if self.native.data_dir.is_some() {
            session
                .state
                .load_prefs(self.prefs.prefs.clone(), self.prefs.is_writable());
        }
        if let Some(notice) = self.prefs.notice.take() {
            session.tell(notice);
        }
        if let Some(main) = self.main.and_then(|id| self.sessions.get(&id)) {
            session.state.theme = main.state.theme;
            session.state.accent = main.state.accent;
        }
        if let Some(shortcut) = &self.quick_shortcut {
            session.tell(NativeEvent::QuickEntry(shortcut.status()));
        }
        session.tell(NativeEvent::AppUpdate(self.updater.status()));

        let others = self.main_windows().count();
        let is_main_view = session.state.view_mode == ViewMode::Main;
        let placement = geometry
            .map(|geo| WindowState {
                width: geo.width,
                height: geo.height,
                x: geo.x,
                y: geo.y,
                is_maximized: geo.is_maximized,
            })
            .or_else(|| {
                self.native
                    .data_dir
                    .as_deref()
                    .filter(|_| is_main_view && self.native.headless.is_none())
                    .map(|dir| WindowState::load(dir, &displays(event_loop)))
            });
        if let Some(headless) = &self.native.headless {
            match Offscreen::new(headless) {
                Ok(mut offscreen) => {
                    let images = offscreen.renderer.images_mut();
                    let client = session.live_client.as_ref();
                    super::images::connect(images, client, &session.failed_images);
                    session.offscreen = Some(offscreen);
                    session.input.use_own_clipboard();
                }
                Err(error) => {
                    self.failure = Some(error);
                    event_loop.exit();
                }
            }
            self.sessions.insert(id, session);
            self.main = Some(id);
            return id;
        }
        session.open_window(event_loop, |attributes| {
            let attributes = if !activate {
                attributes.with_active(false)
            } else {
                attributes
            };
            match placement {
                Some(state) => {
                    let attributes =
                        attributes.with_inner_size(LogicalSize::new(state.width, state.height));
                    match state.x.zip(state.y) {
                        Some((x, y)) => {
                            let offset = if geometry.is_some() {
                                0.0
                            } else {
                                (others as f64 * WINDOW_OFFSET).min(MAX_WINDOW_OFFSET)
                            };
                            attributes.with_position(LogicalPosition::new(x + offset, y + offset))
                        }
                        None => attributes,
                    }
                }
                None => attributes,
            }
        });
        if let (Some(window), Some(state)) = (session.window(), placement) {
            if state.is_maximized && (others == 0 || geometry.is_some()) {
                window.set_maximized(true);
            }
        }
        self.window_state = placement;
        self.sessions.insert(id, session);
        self.main = Some(id);
        id
    }

    fn main_windows(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.sessions
            .keys()
            .copied()
            .filter(|id| Some(*id) != self.quick)
    }

    fn focus_main_window(&mut self, event_loop: &ActiveEventLoop) -> SessionId {
        let id = match self.main {
            Some(id) => id,
            None => self.open_main_window(event_loop),
        };
        focus_macos_application();
        if let Some(window) = self.sessions.get(&id).and_then(|s| s.window()) {
            window.set_minimized(false);
            window.set_visible(true);
            window.focus_window();
        }
        id
    }

    fn close(&mut self, event_loop: &ActiveEventLoop, id: SessionId) -> Result<()> {
        if Some(id) == self.quick {
            return self.hide_quick_entry(true);
        }
        self.stop_recording_for_session(id);
        let saved = self.save_window_state(id);
        self.sessions.remove(&id);
        if self.main == Some(id) {
            let next = self.main_windows().next();
            self.main = next;
        }
        // why: on macOS an app without windows stays in the Dock, and the global shortcut works.
        if self.main.is_none() && (!cfg!(target_os = "macos") || self.native.headless.is_some()) {
            event_loop.exit();
        }
        saved
    }

    fn save_window_state(&mut self, id: SessionId) -> Result<()> {
        self.save_window_at = None;
        let (Some(dir), Some(session)) = (&self.native.data_dir, self.sessions.get(&id)) else {
            return Ok(());
        };
        let Some(window) = session.window() else {
            return Ok(());
        };
        let is_minimized = window.is_minimized().unwrap_or_default();
        if session.state.view_mode != ViewMode::Main
            || is_minimized
            || window.fullscreen().is_some()
        {
            return Ok(());
        }
        let state = if window.is_maximized() {
            WindowState {
                is_maximized: true,
                ..self.window_state.unwrap_or_default()
            }
        } else {
            let scale = window.scale_factor();
            let size = window.inner_size().to_logical::<f64>(scale);
            let position = window
                .outer_position()
                .context("failed to read the window position")?
                .to_logical::<f64>(scale);
            WindowState {
                width: size.width.round(),
                height: size.height.round(),
                x: Some(position.x.round()),
                y: Some(position.y.round()),
                is_maximized: false,
            }
        };
        self.window_state = Some(state);
        state.save(dir)
    }

    fn deliver_waiting(&mut self) {
        let Some(main) = self.main.and_then(|id| self.sessions.get_mut(&id)) else {
            return;
        };
        if let Some((chat_id, until)) = &self.notification_target {
            match main.state.notification_target(chat_id) {
                Some(action) => {
                    main.act(action);
                    self.notification_target = None;
                }
                None if Instant::now() > *until => self.notification_target = None,
                None => {}
            }
        }
    }

    fn notify(&self, from: SessionId, notification: ChatNotification) {
        // why: every window hears about the same event, and one notification is enough.
        let Some(main) = self.main.filter(|main| *main == from) else {
            return;
        };
        let is_focused = self
            .sessions
            .get(&main)
            .is_some_and(RogerAppHandler::has_focus);
        if let (Some(notifier), false) = (&self.notifier, is_focused) {
            notifier.show(&Notification {
                title: notification.title,
                body: notification.body,
                chat_id: Some(notification.chat_id),
            });
        }
    }

    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(event) = self
            .backend
            .as_ref()
            .and_then(|backend| backend.try_event())
        {
            match &event {
                BackendEvent::RestartApp => {
                    self.apply_pending = false;
                    self.safe_point_deadline = None;
                    self.is_restarting = true;
                    self.carry_over();
                    event_loop.exit();
                }
                BackendEvent::ApplyReady => {
                    self.apply_pending = true;
                }
                BackendEvent::DevStatus(status)
                    if status.state != roger_core::DevBackendState::WaitingSafePoint =>
                {
                    self.apply_pending = false;
                    self.safe_point_deadline = None;
                    self.last_waiting_reason = None;
                }
                _ => {}
            }
            if matches!(
                event,
                BackendEvent::DevReload {
                    resumed_threads: Ok(_),
                    ..
                }
            ) && !self.template.state.connection.is_demo()
            {
                let sender = self.hub_sender();
                self.hub.on_backend_reconnected(&self.runtime, sender);
            }
            for session in self.sessions.values_mut() {
                if matches!(event, BackendEvent::ViewsBuilt) {
                    session.check_hot_reload_now();
                }
                event.clone().apply(&mut session.state);
                session.mark_dirty(LayoutCause::Native);
            }
        }
        self.deliver_waiting();
        self.restore_screens();
        self.restore_post_layout();
        self.check_safe_point();
        let delivered = self.deliver_quick_entry(event_loop);
        if let Some(id) = self.quick {
            self.report(id, delivered);
        }
        loop {
            let requests: Vec<(SessionId, NativeRequest)> = self
                .sessions
                .iter_mut()
                .flat_map(|(id, session)| {
                    session
                        .native_requests
                        .drain(..)
                        .map(|request| (*id, request))
                })
                .collect();
            if requests.is_empty() {
                break;
            }
            for (id, request) in requests {
                let result = self.perform(event_loop, id, request);
                self.report(id, result);
            }
        }
        if !self.template.state.connection.is_demo() {
            let hub_visible = self
                .sessions
                .values()
                .any(|session| session.state.is_hub_section_visible());
            let is_connected = self
                .sessions
                .values()
                .any(|session| session.state.connection.is_connected());
            let is_disconnected = !is_connected
                && self.sessions.values().any(|session| {
                    matches!(
                        session.state.connection,
                        roger_state::ConnectionStatus::Reconnecting { .. }
                            | roger_state::ConnectionStatus::Offline(_)
                    )
                });
            if self
                .hub
                .needs_sync_update(hub_visible, is_connected, is_disconnected)
            {
                let sender = self.hub_sender();
                self.hub.update_runtime_state(
                    &self.runtime,
                    hub_visible,
                    is_connected,
                    is_disconnected,
                    sender,
                );
            }
        }
    }

    fn report(&mut self, id: SessionId, result: Result<()>) {
        let Err(error) = result else {
            return;
        };
        tracing::warn!("{error:#}");
        let shown_in = if self.sessions.contains_key(&id) && Some(id) != self.quick {
            Some(id)
        } else {
            self.main
        };
        if let Some(session) = shown_in.and_then(|id| self.sessions.get_mut(&id)) {
            session.tell(NativeEvent::Failed(format!("{error:#}")));
        }
    }

    fn perform(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: SessionId,
        request: NativeRequest,
    ) -> Result<()> {
        if self.native.headless.is_some() && !headless::is_allowed(&request) {
            bail!("this needs a window, and Roger runs headless");
        }
        match request {
            NativeRequest::Action(action) => self.perform_action(event_loop, id, action),
            NativeRequest::Notify(notification) => {
                self.notify(id, notification);
                Ok(())
            }
            NativeRequest::ToggleQuickEntry => self.toggle_quick_entry(event_loop),
            NativeRequest::ContextMenu => self.open_context_menu(id),
            NativeRequest::HideQuickEntry => self.hide_quick_entry(true),
            NativeRequest::SubmitQuickEntry(message) => {
                self.submit_quick_entry(event_loop, message)
            }
            NativeRequest::SavePrefs => self.save_prefs(id),
            NativeRequest::Hub(effect) => {
                if !self.template.state.connection.is_demo() {
                    // why: the backend forgets the connection when told, so it must be on disk first.
                    if effect == HubEffect::TransferAcknowledge {
                        self.save_prefs(id)?;
                    }
                    let sender = self.hub_sender();
                    self.hub.handle(&self.runtime, effect, sender);
                }
                Ok(())
            }
            NativeRequest::Close => self.close(event_loop, id),
        }
    }

    fn save_prefs(&mut self, id: SessionId) -> Result<()> {
        let prefs = self.session(id)?.state.prefs.clone();
        // why: another window would otherwise bring back what this one removed when it saves next.
        for (other, session) in &mut self.sessions {
            if *other != id {
                session.state.share_prefs(prefs.clone());
                session.mark_dirty(LayoutCause::Native);
            }
        }
        self.prefs.save(prefs)
    }

    fn tell_all(&mut self, event: &NativeEvent) {
        for session in self.sessions.values_mut() {
            session.tell(event.clone());
        }
    }

    fn target_window(&self) -> Option<SessionId> {
        self.sessions
            .iter()
            .find_map(|(id, session)| session.has_focus().then_some(*id))
            .or(self.main)
    }

    fn menu_command(&mut self, event_loop: &ActiveEventLoop, command: MenuCommand) -> Result<()> {
        let recording = self
            .target_window()
            .and_then(|id| self.sessions.get_mut(&id))
            .filter(|session| session.state.is_recording_shortcut());
        if let (Some(session), Some(key)) = (recording, recorded_key(command)) {
            session.act(key);
            return Ok(());
        }
        match command {
            MenuCommand::Quit => {
                event_loop.exit();
                return Ok(());
            }
            MenuCommand::NewWindow => {
                self.open_main_window(event_loop);
                return Ok(());
            }
            MenuCommand::NewRequest if self.main.is_none() => {
                self.open_main_window(event_loop);
                return Ok(());
            }
            MenuCommand::CheckForUpdates => {
                let proxy = self.proxy.clone();
                updates::check(&self.runtime, &self.updater, move |status| {
                    send(&proxy, NativeAppEvent::UpdateChecked(status));
                });
                return Ok(());
            }
            _ => {}
        }
        let Some(target) = self.target_window() else {
            return Ok(());
        };
        if let Some(actions) = ui_actions(command) {
            let id = if Some(target) == self.quick {
                self.focus_main_window(event_loop)
            } else {
                target
            };
            let session = self.session(id)?;
            for action in actions {
                session.act(action);
            }
            if command == MenuCommand::NewRequest {
                session.focus_field("launcher-input");
            }
            return Ok(());
        }
        let session = self.session(target)?;
        if let Some(edit) = edit_command(command) {
            session.edit(edit);
            return Ok(());
        }
        match command {
            MenuCommand::Close if session.has_dismissible_overlay() => {
                session.input.ui.focus.focused_test_id = None;
                session.act(UiAction::CloseOverlay);
            }
            MenuCommand::Close => return self.close(event_loop, target),
            MenuCommand::ActualSize => session.set_zoom(1.0),
            MenuCommand::ZoomIn => session.set_zoom(session.zoom * ZOOM_STEP),
            MenuCommand::ZoomOut => session.set_zoom(session.zoom / ZOOM_STEP),
            MenuCommand::ToggleFullscreen => {
                if let Some(window) = session.window() {
                    toggle_macos_fullscreen(window);
                }
            }
            MenuCommand::KeyboardShortcuts => {
                let message = MessageBox {
                    is_error: false,
                    title: "Keyboard Shortcuts".to_string(),
                    detail: KEYBOARD_SHORTCUTS.to_string(),
                    buttons: vec!["OK".to_string()],
                };
                show_message(self.window_of(target)?, &message, |_| {})?;
            }
            _ => {}
        }
        Ok(())
    }

    fn sync_edit_menu(&self) {
        let Some(menu) = &self.menu else {
            return;
        };
        let state = self
            .target_window()
            .and_then(|id| self.sessions.get(&id))
            .and_then(RogerAppHandler::edit_state);
        menu.set_enabled(|command| can_edit(command, state));
    }

    fn open_context_menu(&mut self, id: SessionId) -> Result<()> {
        let is_quick = Some(id) == self.quick;
        let proxy = self.proxy.clone();
        let on_close = self.signal(|| NativeAppEvent::ContextMenuClosed);
        let session = self.session(id)?;
        let at = session.input.pointer();
        let hit = session.last_frame.hit_test(at);
        let is_editor = is_editor_hit(&session.last_frame, hit);
        let mut target = context_target(hit, is_editor, session.edit_state());
        if !target.is_editable {
            target.has_selection |= session.input.ui.selection().is_some();
        }
        let correction = target
            .is_editable
            .then(|| session.correction_at(at))
            .flatten();
        target.guesses = correction.as_ref().map(|found| found.guesses.clone());
        session.correction = correction;
        let items = context_menu(&target);
        let Some(window) = session.window().filter(|_| !items.is_empty()) else {
            return Ok(());
        };
        let link = target.link;
        show_context_menu(
            window,
            Point::new(at.x * session.zoom, at.y * session.zoom),
            &items,
            move |command| {
                send(
                    &proxy,
                    NativeAppEvent::ContextMenu(id, command, link.clone()),
                );
            },
            on_close,
        )?;
        self.context_menu_open = true;
        if is_quick {
            self.quick_visibility.set_menu_open(true);
        }
        Ok(())
    }

    fn check_safe_point(&mut self) {
        if !self.apply_pending || self.is_restarting {
            return;
        }
        let Some(backend) = &self.backend else {
            return;
        };
        match safe_point::evaluate(
            &self.sessions,
            self.recording.is_some(),
            self.encoding_capture,
            self.context_menu_open,
            super::now_ms(),
        ) {
            None => {
                self.apply_pending = false;
                self.safe_point_deadline = None;
                self.last_waiting_reason = None;
                backend.safe_point_ready();
            }
            Some(blocker) => {
                self.safe_point_deadline = Some(Instant::now() + blocker.next_check_delay());
                let reason = blocker.reason();
                if self.last_waiting_reason.as_deref() != Some(reason.as_str()) {
                    self.last_waiting_reason = Some(reason.clone());
                    backend.set_waiting_reason(Some(reason));
                }
            }
        }
    }

    fn native_event(&mut self, event_loop: &ActiveEventLoop, event: NativeAppEvent) {
        let target = match &event {
            NativeAppEvent::Session(id, _)
            | NativeAppEvent::ContextMenu(id, ..)
            | NativeAppEvent::FileFetched { session: id, .. }
            | NativeAppEvent::RecordingFinished { session: id, .. } => Some(*id),
            _ => self.main,
        };
        let result = self.apply_native_event(event_loop, event);
        match target {
            Some(id) => self.report(id, result),
            None => {
                if let Err(error) = result {
                    tracing::warn!("{error:#}");
                }
            }
        }
    }

    fn forget_spelling_all(&mut self) {
        for session in self.sessions.values_mut() {
            session.input.ui.forget_spelling();
            session.mark_dirty(LayoutCause::Native);
        }
    }

    fn apply_native_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        event: NativeAppEvent,
    ) -> Result<()> {
        match event {
            NativeAppEvent::Session(id, event) => {
                // why: a page or a dialog may still answer after its window was closed.
                let Some(session) = self.sessions.get_mut(&id) else {
                    return Ok(());
                };
                match event {
                    NativeEvent::Web(
                        event @ WebEvent {
                            kind: WebEventKind::Entered | WebEventKind::Left(_),
                            ..
                        },
                    ) => session.page_focus_changed(event),
                    event => session.tell(event),
                }
            }
            NativeAppEvent::Menu(command) => self.menu_command(event_loop, command)?,
            NativeAppEvent::ContextMenu(id, command, link) => match (command, link) {
                (MenuCommand::OpenLink, Some(link)) => open_external(&link)?,
                (MenuCommand::CopyLink, Some(link)) => {
                    self.session(id)?.input.copy_text(&link)?;
                }
                (MenuCommand::Correct(index), _) => self.session(id)?.correct(index.into()),
                (MenuCommand::IgnoreSpelling, _) => {
                    if self.session(id)?.ignore_spelling() {
                        self.forget_spelling_all();
                    }
                }
                (MenuCommand::LearnSpelling, _) => {
                    if self.session(id)?.learn_spelling() {
                        self.forget_spelling_all();
                    }
                }
                _ => {
                    if let Some(edit) = edit_command(command) {
                        self.session(id)?.edit(edit);
                    }
                }
            },
            NativeAppEvent::ContextMenuClosed => {
                self.context_menu_open = false;
                self.quick_visibility.set_menu_open(false);
            }
            NativeAppEvent::ToggleQuickEntry => self.toggle_quick_entry(event_loop)?,
            NativeAppEvent::DockClicked | NativeAppEvent::OpenedAgain => {
                self.focus_main_window(event_loop);
            }
            NativeAppEvent::NotificationClicked(chat) => {
                self.focus_main_window(event_loop);
                self.notification_target =
                    chat.map(|chat| (chat, Instant::now() + NOTIFICATION_TARGET_WAIT));
            }
            NativeAppEvent::Swiped(action) => {
                if let Some(main) = self.main {
                    let session = self.session(main)?;
                    session.dispatch_action(action.into());
                    session.mark_dirty(LayoutCause::Native);
                }
            }
            NativeAppEvent::AppUpdate(status) => self.tell_all(&NativeEvent::AppUpdate(status)),
            NativeAppEvent::UpdateChecked(status) => {
                let Some(dialog) = updates::dialog(&status) else {
                    return Ok(());
                };
                let id = self.focus_main_window(event_loop);
                let proxy = self.proxy.clone();
                show_message(self.window_of(id)?, &dialog.message, move |button| {
                    if let (0, Some(action)) = (button, dialog.on_confirm) {
                        send(&proxy, NativeAppEvent::UpdateDialogAnswered(action));
                    }
                })?;
            }
            NativeAppEvent::UpdateDialogAnswered(action) => {
                let id = self.focus_main_window(event_loop);
                self.perform_action(event_loop, id, action)?;
            }
            NativeAppEvent::Hub(message) => {
                if !self.hub.accept(&message) {
                    return Ok(());
                }
                for session in self.sessions.values_mut() {
                    session.apply_hub_event(message.event.clone());
                }
                let sender = self.hub_sender();
                self.hub
                    .after_event(&self.runtime, &message.event, sender);
            }
            NativeAppEvent::Step(step) => self.step_received(event_loop, step),
            NativeAppEvent::ImageFetched { session, bytes } => {
                write_image(&bytes)?;
                let copied = NativeEvent::Info("Image copied to clipboard".to_string());
                self.session(session)?.tell(copied);
            }
            NativeAppEvent::FileFetched {
                session,
                filename,
                bytes,
            } => self.save_fetched(session, filename, bytes)?,
            NativeAppEvent::WebSnapshotReady {
                shot_id,
                index,
                png,
            } => self.web_snapshot_ready(shot_id, index, png)?,
            NativeAppEvent::RecordingFinished { session, result } => {
                self.recording_finished(session, result)?
            }
        }
        Ok(())
    }

    fn sample_perf(&mut self) -> Result<()> {
        let Some((id, due)) = self.perf_watcher else {
            return Ok(());
        };
        if Instant::now() < due {
            return Ok(());
        }
        let Some(session) = self.sessions.get_mut(&id) else {
            self.perf_watcher = None;
            return Ok(());
        };
        self.perf_watcher = Some((id, Instant::now() + PERF_INTERVAL));
        let is_software = session
            .window_state
            .as_ref()
            .is_some_and(|ws| ws.gpu.adapter.get_info().device_type == wgpu::DeviceType::Cpu);
        session.tell(NativeEvent::PerfSample(roger_shell::perf::sample(
            is_software,
        )?));
        Ok(())
    }

    fn session_of(&self, window_id: WindowId) -> Option<SessionId> {
        self.sessions
            .iter()
            .find_map(|(id, session)| (session.window()?.id() == window_id).then_some(*id))
    }
}

fn displays(event_loop: &ActiveEventLoop) -> Vec<Rect> {
    event_loop
        .available_monitors()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let position = monitor.position().to_logical::<f32>(scale);
            let size = monitor.size().to_logical::<f32>(scale);
            Rect::new(position.x, position.y, size.width, size.height)
        })
        .collect()
}

fn sooner(a: ControlFlow, b: ControlFlow) -> ControlFlow {
    match (a, b) {
        (ControlFlow::Poll, _) | (_, ControlFlow::Poll) => ControlFlow::Poll,
        (ControlFlow::Wait, other) | (other, ControlFlow::Wait) => other,
        (ControlFlow::WaitUntil(a), ControlFlow::WaitUntil(b)) => ControlFlow::WaitUntil(a.min(b)),
    }
}

impl ApplicationHandler<AppUserEvent> for NativeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.first.is_none() {
            return;
        }
        let started = self.start();
        let id = self.open_main_window(event_loop);
        self.report(id, started);
        self.restore_unsent(event_loop, id);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppUserEvent) {
        match event {
            AppUserEvent::Wake => {
                for session in self.sessions.values_mut() {
                    session.user_event(event_loop, AppUserEvent::Wake);
                }
            }
            AppUserEvent::ImageReady => {
                for session in self.sessions.values_mut() {
                    session.user_event(event_loop, AppUserEvent::ImageReady);
                }
            }
            AppUserEvent::Native(event) => self.native_event(event_loop, event),
            AppUserEvent::Accessibility(event) => {
                let session = self
                    .session_of(event.window_id)
                    .and_then(|id| self.sessions.get_mut(&id));
                if let Some(session) = session {
                    session.user_event(event_loop, AppUserEvent::Accessibility(event));
                }
            }
        }
        self.settle(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(id) = self.session_of(window_id) else {
            return;
        };
        let is_quick = Some(id) == self.quick;
        let mut result = Ok(());
        match &event {
            WindowEvent::Focused(is_focused) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    session.tell(NativeEvent::WindowFocused(*is_focused));
                }
                if *is_focused && is_quick {
                    self.quick_visibility.focus();
                } else if *is_focused {
                    self.main = Some(id);
                } else if is_quick {
                    let hide = self.quick_visibility.blur(Instant::now());
                    result = self.apply_hide(hide);
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) if self.main == Some(id) => {
                self.save_window_at = Some(Instant::now() + SAVE_WINDOW_DELAY);
            }
            _ => {}
        }
        self.report(id, result);
        if let Some(session) = self.sessions.get_mut(&id) {
            session.window_event(event_loop, window_id, event);
        }
        self.settle(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let (Some(due), Some(id)) = (self.save_window_at, self.main) {
            if Instant::now() >= due {
                if let Err(error) = self.save_window_state(id) {
                    tracing::warn!("{error:#}");
                }
            }
        }
        self.close_idle_quick_entry();
        if let Err(error) = self.sample_perf() {
            self.perf_watcher = None;
            tracing::warn!("{error:#}");
        }
        self.tick_recording();

        let mut next = ControlFlow::Wait;
        for session in self.sessions.values_mut() {
            session.about_to_wait(event_loop);
            if session.offscreen.is_some() && session.redraw_needed {
                session.render_now();
            }
            next = sooner(next, event_loop.control_flow());
        }
        let own_deadlines = [
            self.save_window_at,
            self.quick_visibility.idle_deadline(),
            self.perf_watcher.map(|(_, due)| due),
            self.quick_submits.front().map(|(_, until)| *until),
            self.recording_deadline(),
            self.safe_point_deadline,
            self.restart.post_layout_deadline(),
        ];
        for deadline in own_deadlines.into_iter().flatten() {
            next = sooner(next, ControlFlow::WaitUntil(deadline));
        }
        self.run_step(event_loop);
        if self.step.is_some() {
            next = sooner(next, ControlFlow::WaitUntil(Instant::now() + STEP_RETRY));
        }
        event_loop.set_control_flow(next);
        self.settle(event_loop);
        self.sync_edit_menu();
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(id) = self.main {
            if let Err(error) = self.save_window_state(id) {
                tracing::warn!("{error:#}");
            }
        }
        if self.is_restarting && self.restart.carried_out.is_none() {
            self.carry_over();
        }
        self.sessions.clear();
        if !self.is_restarting {
            self.backend = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_wakes_for_the_earliest_deadline() {
        let now = Instant::now();
        let (soon, late) = (
            ControlFlow::WaitUntil(now),
            ControlFlow::WaitUntil(now + Duration::from_secs(1)),
        );
        assert_eq!(sooner(ControlFlow::Wait, late), late);
        assert_eq!(sooner(late, soon), soon);
        assert_eq!(sooner(soon, ControlFlow::Poll), ControlFlow::Poll);
    }
}
