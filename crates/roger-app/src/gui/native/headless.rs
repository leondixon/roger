//! why: a headless run must show no window, Dock icon or dialog, and must not take focus.

use super::*;
use crate::gui::effects::EventReplay;
use crate::gui::Offscreen;
use anyhow::{bail, Context};
use roger_core::{ImeEvent, KeyCode, Modifiers};
use roger_test::{assert_node, parse_chord, shortcut_action, point_on, TestStep};
use serde_json::json;
use std::io::Read;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton};
use winit::keyboard::ModifiersState;

const STEP_TIMEOUT: Duration = Duration::from_secs(60);

pub struct HeadlessOptions {
    pub viewport: Size,
    pub scale: f32,
    pub reads_steps: bool,
    pub bench_frames: bool,
}

/// why: steps wait for the node they name, because a live app changes on its own.
pub(super) struct PendingStep {
    step: TestStep,
    since: Instant,
    until: Instant,
}

pub(super) fn is_allowed(request: &NativeRequest) -> bool {
    matches!(
        request,
        NativeRequest::Action(
            NativeAction::WatchPerf(_)
                | NativeAction::CopyText(_)
                | NativeAction::CaptureScreenshot
                | NativeAction::ToggleScreenRecording
        ) | NativeRequest::Notify(_)
            | NativeRequest::HideQuickEntry
            | NativeRequest::SavePrefs
            | NativeRequest::Hub(_)
            | NativeRequest::Close
    )
}

/// why: reads single bytes so nothing is lost in a buffer when dev mode restarts the app.
fn read_line(mut from: impl Read) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut byte = [0];
    while from.read(&mut byte)? == 1 {
        if byte[0] == b'\n' {
            return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
        }
        line.push(byte[0]);
    }
    Ok((!line.is_empty()).then(|| String::from_utf8_lossy(&line).into_owned()))
}

pub(super) fn read_steps(proxy: EventLoopProxy<AppUserEvent>) -> std::sync::mpsc::Sender<()> {
    let (next, wanted) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::os::fd::AsFd;
        let stdin = std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map(std::fs::File::from);
        let mut stdin = match stdin {
            Ok(stdin) => stdin,
            Err(error) => {
                send(&proxy, NativeAppEvent::Step(Err(error.into())));
                return;
            }
        };
        while wanted.recv().is_ok() {
            let step = read_line(&mut stdin)
                .context("failed to read a step from stdin")
                .and_then(|line| {
                    line.map(|line| {
                        serde_json::from_str(&line)
                            .with_context(|| format!("invalid step '{line}'"))
                    })
                    .transpose()
                });
            send(&proxy, NativeAppEvent::Step(step));
        }
    });
    next
}

impl NativeApp {
    pub(super) fn step_received(
        &mut self,
        event_loop: &ActiveEventLoop,
        step: Result<Option<TestStep>>,
    ) {
        match step {
            Ok(Some(step)) => {
                let since = Instant::now();
                let extra = match step {
                    TestStep::Wait { seconds } => Duration::try_from_secs_f64(seconds),
                    _ => Ok(Duration::ZERO),
                };
                self.step = Some(PendingStep {
                    step,
                    since,
                    until: since + STEP_TIMEOUT + extra.unwrap_or_default(),
                });
            }
            Ok(None) => event_loop.exit(),
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    pub(super) fn run_step(&mut self, event_loop: &ActiveEventLoop) {
        if self.is_restarting {
            return;
        }
        let Some(PendingStep { step, since, until }) = self.step.take() else {
            return;
        };
        let result = self
            .main
            .and_then(|id| self.sessions.get_mut(&id))
            .context("no window is open")
            .and_then(|session| {
                let output = session.run_step(event_loop, &step, since)?;
                let bench = session.bench_step_frame(&step)?;
                Ok((output, bench, session.layout_stats.take_report()))
            });
        match result {
            Ok((output, Some((layout_ms, gpu_ms, first_ms)), layouts)) => {
                println!(
                    "{}",
                    json!({
                        "step": step,
                        "output": output,
                        "layout_ms": (layout_ms * 1000.0).round() / 1000.0,
                        "gpu_ms": (gpu_ms * 1000.0).round() / 1000.0,
                        "frame_ms": ((layout_ms + gpu_ms) * 1000.0).round() / 1000.0,
                        "first_picture_ms": first_ms.map(|v| (v * 100.0).round() / 100.0),
                        "layouts": layouts,
                    })
                );
                self.ask_for_step();
            }
            Ok((output, None, _)) => {
                println!("{}", json!({ "step": step, "output": output }));
                self.ask_for_step();
            }
            Err(_) if Instant::now() < until => {
                self.step = Some(PendingStep { step, since, until });
            }
            Err(error) => {
                self.failure = Some(error.context(format!("step failed: {}", json!(step))));
                event_loop.exit();
            }
        }
    }

    pub(super) fn ask_for_step(&self) {
        if let Some(next) = &self.next_step {
            // why: the reader is gone only after it reported why, and that ends the app.
            let _ = next.send(());
        }
    }
}

impl RogerAppHandler {
    fn run_step(
        &mut self,
        event_loop: &ActiveEventLoop,
        step: &TestStep,
        since: Instant,
    ) -> Result<Option<String>> {
        if let TestStep::Wait { seconds } = step {
            if since.elapsed().as_secs_f64() < *seconds {
                bail!("still waiting");
            }
        }
        // why: a step must see what the one before it changed.
        if self.stream_dirty {
            self.stream_dirty = false;
            self.layout_due.mark(LayoutCause::Stream);
        }
        self.render_now();
        self.last_layout_ms = 0.0;
        match step {
            TestStep::Click { test_id } => {
                let at = self.point_on(test_id)?;
                self.last_layout_ms = 0.0;
                self.click(event_loop, at, MouseButton::Left);
            }
            TestStep::ClickPoint { x, y } => {
                self.click(event_loop, Point::new(*x, *y), MouseButton::Left);
            }
            TestStep::DoubleClick { test_id } => {
                let at = self.point_on(test_id)?;
                self.click(event_loop, at, MouseButton::Left);
                self.click(event_loop, at, MouseButton::Left);
            }
            TestStep::RightClick { test_id } => {
                let at = self.point_on(test_id)?;
                self.click(event_loop, at, MouseButton::Right);
            }
            TestStep::ShiftClick { test_id } => {
                let at = self.point_on(test_id)?;
                self.hold(event_loop, ModifiersState::SHIFT);
                self.click(event_loop, at, MouseButton::Left);
                self.hold(event_loop, ModifiersState::empty());
            }
            TestStep::CmdClick { test_id } => {
                let at = self.point_on(test_id)?;
                self.hold(event_loop, ModifiersState::SUPER);
                self.click(event_loop, at, MouseButton::Left);
                self.hold(event_loop, ModifiersState::empty());
            }
            TestStep::Hover { test_id } => {
                let at = self.point_on(test_id)?;
                self.last_layout_ms = 0.0;
                self.move_pointer(event_loop, at);
            }
            TestStep::PointerDown { test_id } => {
                let at = self.point_on(test_id)?;
                self.move_pointer(event_loop, at);
                self.press(event_loop, ElementState::Pressed, MouseButton::Left);
            }
            TestStep::PointerUp { test_id } => {
                let at = self.point_on(test_id)?;
                self.move_pointer(event_loop, at);
                self.press(event_loop, ElementState::Released, MouseButton::Left);
            }
            TestStep::PointerLeave => {
                self.send_input(InputEvent::PointerLeave);
            }
            TestStep::Drag { from, to } => {
                let (start, end) = (self.point_on(from)?, self.center_of(to)?);
                self.move_pointer(event_loop, start);
                self.press(event_loop, ElementState::Pressed, MouseButton::Left);
                let halfway = Point::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0);
                self.move_pointer(event_loop, halfway);
                self.move_pointer(event_loop, end);
                self.press(event_loop, ElementState::Released, MouseButton::Left);
            }
            TestStep::DropFiles { test_id, paths } => {
                let point = self.point_on(test_id)?;
                self.send_files(InputEvent::FilesHover { point });
                self.send_files(InputEvent::FilesDrop {
                    point,
                    paths: paths.clone(),
                });
            }
            TestStep::Scroll {
                test_id,
                dx,
                dy,
                cmd,
            } => {
                let at = self.center_of(test_id)?;
                self.move_pointer(event_loop, at);
                self.send_input(InputEvent::Scroll {
                    delta_x: *dx,
                    delta_y: *dy,
                    precise: true,
                    modifiers: Modifiers {
                        cmd: *cmd,
                        ..Modifiers::default()
                    },
                });
            }
            TestStep::TypeText { text } => {
                if !self.send_input(InputEvent::TextInput(text.clone())) {
                    self.act(UiAction::TypeText(text.clone()));
                }
            }
            TestStep::PressKey { key } => self.press_key(key)?,
            TestStep::ImePreedit { text } => {
                self.send_input(InputEvent::Ime(ImeEvent::Preedit {
                    text: text.clone(),
                    cursor: Some((text.len(), text.len())),
                }));
            }
            TestStep::ImeCommit { text } => {
                self.send_input(InputEvent::Ime(ImeEvent::Commit(text.clone())));
            }
            TestStep::Wait { .. } => {}
            TestStep::SetTheme { theme } => self.act(UiAction::SetTheme(*theme)),
            TestStep::SetAccent { accent } => self.act(UiAction::SetAccent(*accent)),
            TestStep::SetViewMode { mode } => {
                self.state.view_mode = *mode;
                self.mark_dirty(LayoutCause::Native);
            }
            TestStep::ReplayEvents {
                events,
                every_ms,
                count,
            } => {
                let events = events
                    .iter()
                    .map(|event| serde_json::from_value(event.clone()))
                    .collect::<Result<Vec<_>, _>>()
                    .context("invalid server event")?;
                if events.is_empty() {
                    bail!("no events to replay");
                }
                self.replay = Some(EventReplay {
                    events,
                    every: Duration::from_millis(*every_ms),
                    sent: 0,
                    count: *count,
                    next_at: Instant::now(),
                });
            }
            TestStep::ReloadTokens => self.act(UiAction::ReloadTokens),
            TestStep::AssertNode { .. } => assert_node(&self.last_frame.ui_tree, step)?,
            TestStep::AssertAbsent { test_id } => {
                if self.last_frame.ui_tree.find_by_test_id(test_id).is_some() {
                    bail!("'{test_id}' is on screen");
                }
            }
            TestStep::AssertFocus {
                test_id,
                selected_text,
            } => self.assert_focus(test_id, selected_text.as_deref())?,
            TestStep::Shot { path } => self.save_shot(Path::new(path))?,
            TestStep::DumpTree { bounds, path } => {
                let tree = if *bounds {
                    self.last_frame.ui_tree.format_indented_with_bounds()
                } else {
                    self.last_frame.ui_tree.format_indented()
                };
                if let Some(path) = path {
                    std::fs::write(path, &tree)
                        .with_context(|| format!("failed to write tree to {path}"))?;
                    return Ok(None);
                }
                return Ok(Some(tree));
            }
            TestStep::SetTime { .. } | TestStep::RecordFrames { .. } => {
                bail!("a running app keeps its own time; use `roger-app test script` for this step")
            }
        }
        Ok(None)
    }

    fn point_on(&mut self, test_id: &str) -> Result<Point> {
        self.center_of(test_id)?;
        let id = test_id.to_string();
        self.input
            .ui
            .command(UiCommand::ScrollIntoView { id }, &self.last_frame);
        self.mark_dirty(LayoutCause::Native);
        self.render_now();
        point_on(&self.last_frame, test_id)
    }

    fn center_of(&self, test_id: &str) -> Result<Point> {
        let node = self.last_frame.ui_tree.find_by_test_id(test_id);
        let node = node.with_context(|| format!("no node found for test_id '{test_id}'"))?;
        Ok(node.bounds.center())
    }

    fn press_key(&mut self, chord: &str) -> Result<()> {
        let (key, modifiers) = parse_chord(chord)?;
        let focused = self.input.ui.focus.focused_test_id.as_deref();
        let held = self.input.ui.is_settling(self.input.now());
        if let Some(action) =
            shortcut_action(&self.state, &self.last_frame, focused, key, modifiers, held)
        {
            self.act(action);
            return Ok(());
        }
        if self.send_input(InputEvent::KeyDown { key, modifiers }) {
            return Ok(());
        }
        if modifiers != Modifiers::default() {
            bail!("no element used '{chord}', and window shortcuts need a real key press");
        }
        let action = match key {
            KeyCode::Enter => UiAction::SubmitActiveInput,
            KeyCode::Backspace => UiAction::BackspaceInput,
            KeyCode::Left => UiAction::PrevDeckCard,
            KeyCode::Right => UiAction::NextDeckCard,
            KeyCode::Escape => {
                self.input.ui.focus.focused_test_id = None;
                UiAction::CloseOverlay
            }
            _ => return Ok(()),
        };
        self.act(action);
        Ok(())
    }

    fn assert_focus(&self, test_id: &str, selected_text: Option<&str>) -> Result<()> {
        let focused = self.input.ui.focus.focused_test_id.as_deref();
        if focused != Some(test_id) {
            bail!("expected the focus on '{test_id}', got {focused:?}");
        }
        let selected = self.input.ui.editors.get(test_id).map(|e| e.selected_text());
        if selected_text.is_some() && selected != selected_text {
            bail!("'{test_id}' has {selected:?} selected, not {selected_text:?}");
        }
        Ok(())
    }

    fn hold(&mut self, event_loop: &ActiveEventLoop, keys: ModifiersState) {
        self.window_event(
            event_loop,
            WindowId::dummy(),
            WindowEvent::ModifiersChanged(keys.into()),
        );
    }

    fn move_pointer(&mut self, event_loop: &ActiveEventLoop, to: Point) {
        self.window_event(
            event_loop,
            WindowId::dummy(),
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(f64::from(to.x), f64::from(to.y)),
            },
        );
    }

    fn press(&mut self, event_loop: &ActiveEventLoop, state: ElementState, button: MouseButton) {
        self.window_event(
            event_loop,
            WindowId::dummy(),
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button,
            },
        );
    }

    fn click(&mut self, event_loop: &ActiveEventLoop, at: Point, button: MouseButton) {
        self.move_pointer(event_loop, at);
        self.press(event_loop, ElementState::Pressed, button);
        self.press(event_loop, ElementState::Released, button);
    }

    fn bench_step_frame(&mut self, step: &TestStep) -> Result<Option<(f64, f64, Option<f64>)>> {
        if !self.offscreen.as_ref().is_some_and(|o| o.bench_frames) {
            return Ok(None);
        }
        if matches!(step, TestStep::DumpTree { .. } | TestStep::Shot { .. }) {
            return Ok(Some((self.last_layout_ms, 0.0, self.first_picture_ms)));
        }
        if matches!(step, TestStep::Wait { .. }) {
            let needs_warmup = self.offscreen.as_ref().is_some_and(|o| !o.warmed_up)
                && self.state.first_load().is_none()
                && !self.last_frame.paint_list.commands.is_empty();
            if !needs_warmup {
                return Ok(Some((self.last_layout_ms, 0.0, self.first_picture_ms)));
            }
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            let clear = match self.state.view_mode {
                ViewMode::QuickEntry => Color::TRANSPARENT,
                ViewMode::Main => tokens.bg_sidebar,
            };
            let offscreen = self
                .offscreen
                .as_mut()
                .context("only a headless app benches frames")?;
            let t0 = Instant::now();
            let _ = offscreen.renderer.render_gpu_synced(
                &self.last_frame.paint_list,
                &self.fonts,
                self.last_viewport,
                offscreen.scale,
                clear,
            )?;
            let gpu_ms = t0.elapsed().as_secs_f64() * 1000.0;
            offscreen.warmed_up = true;
            if let Some(first) = self.first_picture_ms.as_mut() {
                *first += gpu_ms;
            }
            return Ok(Some((self.last_layout_ms, gpu_ms, self.first_picture_ms)));
        }
        self.render_now();
        let layout_ms = self.last_layout_ms;
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let clear = match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        };
        let offscreen = self.offscreen.as_mut().context("only a headless app benches frames")?;
        let t0 = Instant::now();
        let _ = offscreen.renderer.render_gpu_synced(
            &self.last_frame.paint_list,
            &self.fonts,
            self.last_viewport,
            offscreen.scale,
            clear,
        )?;
        let gpu_ms = t0.elapsed().as_secs_f64() * 1000.0;
        offscreen.warmed_up = true;
        Ok(Some((layout_ms, gpu_ms, self.first_picture_ms)))
    }

    fn save_shot(&mut self, path: &Path) -> Result<()> {
        let offscreen = self.offscreen.as_mut().context("only a headless app takes shots")?;
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let clear = match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        };
        offscreen.renderer.load_images(
            &self.last_frame.paint_list,
            &self.fonts,
            self.last_viewport,
        )?;
        let png = offscreen.renderer.render_png_bytes(
            &self.last_frame.paint_list,
            &self.fonts,
            self.last_viewport,
            offscreen.scale,
            clear,
        )?;
        std::fs::write(path, png).with_context(|| format!("failed to write {}", path.display()))
    }
}

impl Offscreen {
    pub(super) fn new(options: &HeadlessOptions) -> Result<Self> {
        Ok(Self {
            viewport: options.viewport,
            scale: options.scale,
            bench_frames: options.bench_frames,
            warmed_up: false,
            renderer: OffscreenRenderer::new()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_one_line_at_a_time_and_leaves_the_rest() {
        let mut input = "first\nsecond".as_bytes();
        assert_eq!(read_line(&mut input).unwrap().as_deref(), Some("first"));
        assert_eq!(input, b"second");
        assert_eq!(read_line(&mut input).unwrap().as_deref(), Some("second"));
        assert_eq!(read_line(&mut input).unwrap(), None);
    }

    #[test]
    fn nothing_that_shows_on_the_desktop_is_allowed() {
        use roger_state::features::shell::QuickMessage;

        for request in [
            NativeRequest::Action(NativeAction::OpenExternal("https://example.com".into())),
            NativeRequest::Action(NativeAction::PickFiles),
            NativeRequest::ContextMenu,
            NativeRequest::ToggleQuickEntry,
            NativeRequest::SubmitQuickEntry(QuickMessage {
                text: "text".into(),
                project: None,
            }),
        ] {
            assert!(!is_allowed(&request), "{request:?}");
        }
        assert!(is_allowed(&NativeRequest::Close));
    }
}
