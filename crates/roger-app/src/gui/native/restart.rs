use super::*;
use roger_kit::KitSnapshot;
use roger_shell::{macos_app_is_active, minimize_macos_window};
use roger_state::features::shell::RestartState;
use serde::{Deserialize, Serialize};

const POST_LAYOUT_RESTORE_WINDOW: Duration = Duration::from_millis(1500);
const POST_LAYOUT_RETRY_STEP: Duration = Duration::from_millis(80);

fn default_true() -> bool {
    true
}

fn default_zoom() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct WindowSnapshot {
    pub width: f64,
    pub height: f64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub is_minimized: bool,
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    pub is_focused: bool,
}

impl Default for WindowSnapshot {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 820.0,
            x: None,
            y: None,
            is_maximized: false,
            is_fullscreen: false,
            is_minimized: false,
            zoom: 1.0,
            is_focused: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CarriedWindow {
    pub geometry: Option<WindowSnapshot>,
    pub kit: Option<serde_json::Value>,
    pub state: RestartState,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Carried {
    version: u32,
    #[serde(default = "default_true")]
    was_app_focused: bool,
    quick_visible: bool,
    windows: Vec<CarriedWindow>,
    quick: Option<QuickDraft>,
}

impl Default for Carried {
    fn default() -> Self {
        Self {
            version: 2,
            was_app_focused: true,
            quick_visible: false,
            windows: Vec::new(),
            quick: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct QuickDraft {
    pub text: String,
    pub project: Option<String>,
}

pub(super) struct PostLayoutRestore {
    id: SessionId,
    state: RestartState,
    kit: Option<KitSnapshot>,
    deadline: Instant,
    applied_focus: bool,
}

pub(super) struct Restart {
    windows: Vec<CarriedWindow>,
    screens: Vec<(SessionId, CarriedWindow)>,
    post_layout: Vec<PostLayoutRestore>,
    was_app_focused: bool,
    quick_visible: bool,
    auto_restarted: bool,
    announced_restore: bool,
    pub quick: Option<QuickDraft>,
    pub carried_out: Option<String>,
}

impl Default for Restart {
    fn default() -> Self {
        Self {
            windows: Vec::new(),
            screens: Vec::new(),
            post_layout: Vec::new(),
            was_app_focused: true,
            quick_visible: false,
            auto_restarted: false,
            announced_restore: false,
            quick: None,
            carried_out: None,
        }
    }
}

impl Restart {
    #[cfg(target_os = "macos")]
    pub fn should_activate_on_launch(backend: Option<&BackendHandle>) -> bool {
        let Some(json) = backend.and_then(BackendHandle::carried) else {
            return true;
        };
        serde_json::from_str::<Carried>(json)
            .map(|c| c.was_app_focused)
            .unwrap_or(true)
    }

    pub fn from_backend(backend: Option<&BackendHandle>) -> Self {
        let auto_restarted = backend.is_some_and(BackendHandle::was_auto_restarted);
        let Some(json) = backend.and_then(BackendHandle::carried) else {
            return Self {
                auto_restarted,
                ..Self::default()
            };
        };
        match serde_json::from_str::<Carried>(json) {
            Ok(carried) => Self {
                windows: carried.windows,
                was_app_focused: carried.was_app_focused,
                quick_visible: carried.quick_visible,
                quick: carried.quick,
                auto_restarted,
                ..Self::default()
            },
            // why: the new build may hold its state differently; it still has to start.
            Err(error) => {
                tracing::warn!("what was open before the restart is not readable: {error}");
                Self {
                    auto_restarted,
                    ..Self::default()
                }
            }
        }
    }

    pub fn was_app_focused(&self) -> bool {
        self.was_app_focused
    }

    pub fn first_window_geometry(&self) -> Option<WindowSnapshot> {
        self.windows.first().and_then(|w| w.geometry.clone())
    }

    pub fn post_layout_deadline(&self) -> Option<Instant> {
        if self.post_layout.is_empty() {
            None
        } else {
            Some(Instant::now() + POST_LAYOUT_RETRY_STEP)
        }
    }
}

fn capture_window_snapshot(session: &RogerAppHandler) -> Option<WindowSnapshot> {
    let window = session.window()?;
    let scale = window.scale_factor();
    let size = window.inner_size().to_logical::<f64>(scale);
    let pos = window
        .outer_position()
        .ok()
        .map(|p| p.to_logical::<f64>(scale));
    Some(WindowSnapshot {
        width: size.width.round(),
        height: size.height.round(),
        x: pos.map(|p| p.x.round()),
        y: pos.map(|p| p.y.round()),
        is_maximized: window.is_maximized(),
        is_fullscreen: window.fullscreen().is_some(),
        is_minimized: window.is_minimized().unwrap_or(false),
        zoom: session.zoom,
        is_focused: session.has_focus(),
    })
}

impl NativeApp {
    pub(super) fn restore_unsent(&mut self, event_loop: &ActiveEventLoop, first: SessionId) {
        let windows = std::mem::take(&mut self.restart.windows);
        let was_focused = self.restart.was_app_focused;
        for (index, window) in windows.into_iter().enumerate() {
            let id = if index == 0 {
                first
            } else {
                self.open_main_window_with_geometry(
                    event_loop,
                    window.geometry.as_ref(),
                    was_focused,
                )
            };
            if let Some(session) = self.sessions.get_mut(&id) {
                if let Some(geo) = &window.geometry {
                    if (geo.zoom - 1.0).abs() > 0.001 {
                        session.set_zoom(geo.zoom);
                    }
                    if let Some(win) = session.window() {
                        if geo.is_minimized {
                            minimize_macos_window(win);
                        } else if geo.is_fullscreen {
                            toggle_macos_fullscreen(win);
                        }
                    }
                }
                session.state.restore_unsent(&window.state);
                session.mark_dirty(LayoutCause::Native);
                self.restart.screens.push((id, window));
            }
        }
        if self.restart.quick_visible && was_focused && self.native.headless.is_none() {
            self.restart.quick_visible = false;
            let _ = self.toggle_quick_entry(event_loop);
        }
    }

    pub(super) fn restore_screens(&mut self) {
        let sessions = &mut self.sessions;
        let post_layout = &mut self.restart.post_layout;
        let deadline = Instant::now() + POST_LAYOUT_RESTORE_WINDOW;
        self.restart.screens.retain(|(id, window)| {
            let Some(session) = sessions.get_mut(id) else {
                return false;
            };
            if !session.is_ready_for_restore() {
                return true;
            }
            session.restore_screen(&window.state);
            let kit = window
                .kit
                .clone()
                .and_then(|val| serde_json::from_value::<KitSnapshot>(val).ok());
            post_layout.push(PostLayoutRestore {
                id: *id,
                state: window.state.clone(),
                kit,
                deadline,
                applied_focus: false,
            });
            false
        });
    }

    pub(super) fn restore_post_layout(&mut self) {
        if self.restart.post_layout.is_empty() {
            return;
        }
        let now = Instant::now();
        let sessions = &mut self.sessions;
        self.restart.post_layout.retain_mut(|item| {
            let Some(session) = sessions.get_mut(&item.id) else {
                return false;
            };
            session.state.restore_scroll(&item.state);
            let mut remaining = 0usize;
            if let Some(kit) = &item.kit {
                if !item.applied_focus {
                    session.input.ui.restore_focus(kit);
                    item.applied_focus = true;
                }
                remaining = session.input.ui.apply_scroll_snapshot(kit)
                    + session.input.ui.apply_caret_snapshot(kit);
            }
            session.mark_dirty(LayoutCause::Native);
            remaining > 0 && now < item.deadline
        });
        if self.restart.post_layout.is_empty()
            && self.restart.screens.is_empty()
            && self.restart.auto_restarted
            && !self.restart.announced_restore
        {
            self.restart.announced_restore = true;
            if let Some(session) = self.main.and_then(|id| self.sessions.get_mut(&id)) {
                session.state.set_success_toast("Updated & restored");
                session.mark_dirty(LayoutCause::Native);
            }
        }
    }

    pub(super) fn carry_over(&mut self) {
        let main = self.main;
        let mut ids: Vec<SessionId> = self.main_windows().collect();
        ids.sort_by_key(|id| Some(*id) != main);
        let was_app_focused = if self.native.headless.is_some() {
            self.sessions.values().any(RogerAppHandler::has_focus)
        } else {
            macos_app_is_active() || self.sessions.values().any(RogerAppHandler::has_focus)
        };
        let mut carried = Carried {
            version: 2,
            was_app_focused,
            quick_visible: self.quick_visibility.is_visible(),
            windows: Vec::new(),
            quick: None,
        };
        for id in ids {
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            let geometry = capture_window_snapshot(session);
            let kit = serde_json::to_value(session.input.ui.capture_snapshot()).ok();
            // why: a restart during startup must not lose what the last one had not restored yet.
            let waiting = self.restart.screens.iter().find(|(open, _)| *open == id);
            let state = match waiting {
                Some((_, window)) => window.state.clone(),
                None => session.state.restart_state(),
            };
            carried.windows.push(CarriedWindow {
                geometry,
                kit,
                state,
            });
        }
        carried.quick = self
            .quick
            .and_then(|id| self.sessions.get(&id))
            .filter(|session| !session.state.composer_text.trim().is_empty())
            .map(|session| QuickDraft {
                text: session.state.composer_text.clone(),
                project: session.state.selected_project.clone(),
            })
            .or_else(|| self.restart.quick.take());
        match serde_json::to_string(&carried) {
            Ok(json) => self.restart.carried_out = Some(json),
            Err(error) => tracing::warn!("unsent text cannot be kept: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carried_v2_round_trips_geometry_focus_and_kit_tolerantly() {
        let carried = Carried {
            version: 2,
            was_app_focused: false,
            quick_visible: true,
            windows: vec![CarriedWindow {
                geometry: Some(WindowSnapshot {
                    width: 1440.0,
                    height: 900.0,
                    x: Some(120.0),
                    y: Some(80.0),
                    is_maximized: false,
                    is_fullscreen: true,
                    is_minimized: false,
                    zoom: 1.2,
                    is_focused: true,
                }),
                kit: Some(serde_json::json!({"unexpected": true})),
                state: RestartState::default(),
            }],
            quick: Some(QuickDraft {
                text: "hello".into(),
                project: Some("roger".into()),
            }),
        };
        let raw = serde_json::to_string(&carried).unwrap();
        let parsed: Carried = serde_json::from_str(&raw).unwrap();
        assert!(!parsed.was_app_focused);
        assert!(parsed.quick_visible);
        let geo = parsed.windows[0].geometry.as_ref().unwrap();
        assert_eq!(geo.width, 1440.0);
        assert!(geo.is_fullscreen);
        assert!((geo.zoom - 1.2).abs() < 0.001);
        let kit = parsed.windows[0]
            .kit
            .clone()
            .and_then(|v| serde_json::from_value::<KitSnapshot>(v).ok());
        assert_eq!(kit, Some(KitSnapshot::default()));
    }
}
