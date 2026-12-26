//! Runs the app without showing anything: no window, no Dock icon, no focus, no dialogs.

use super::*;
use crate::gui::Offscreen;
use anyhow::{bail, Context};
use roger_test::{assert_node, TestStep};
use serde_json::json;
use std::io::Read;
use winit::dpi::PhysicalPosition;
use winit::event::DeviceId;

const STEP_TIMEOUT: Duration = Duration::from_secs(60);

pub struct HeadlessOptions {
    pub viewport: Size,
    pub scale: f32,
    /// Reads test steps from stdin, one JSON object a line, and quits when it ends.
    pub reads_steps: bool,
}

/// Steps wait for the node they name, because a live app changes on its own.
pub(super) struct PendingStep {
    step: TestStep,
    until: Instant,
}

pub(super) fn is_allowed(request: &NativeRequest) -> bool {
    matches!(
        request,
        NativeRequest::Action(NativeAction::WatchPerf(_))
            | NativeRequest::Notify(_)
            | NativeRequest::HideQuickEntry
            | NativeRequest::Close
    )
}

/// Reads bytes singly so that nothing is lost in a buffer when dev mode restarts the app.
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
                self.step = Some(PendingStep {
                    step,
                    until: Instant::now() + STEP_TIMEOUT,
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
        let Some(PendingStep { step, until }) = self.step.take() else {
            return;
        };
        let result = self
            .main
            .and_then(|id| self.sessions.get_mut(&id))
            .context("no window is open")
            .and_then(|session| session.run_step(event_loop, &step));
        match result {
            Ok(output) => {
                println!("{}", json!({ "step": step, "output": output }));
                self.ask_for_step();
            }
            Err(_) if Instant::now() < until => self.step = Some(PendingStep { step, until }),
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
    fn run_step(&mut self, event_loop: &ActiveEventLoop, step: &TestStep) -> Result<Option<String>> {
        // why: a step must see what the one before it changed.
        self.render_now();
        match step {
            TestStep::Click { test_id } => {
                let at = self.center_of(test_id)?;
                self.move_pointer(event_loop, at);
                self.click(event_loop);
            }
            TestStep::ClickPoint { x, y } => {
                self.move_pointer(event_loop, Point::new(*x, *y));
                self.click(event_loop);
            }
            TestStep::Hover { test_id } => {
                let at = self.center_of(test_id)?;
                self.move_pointer(event_loop, at);
            }
            TestStep::TypeText { text } => self.act(UiAction::TypeText(text.clone())),
            TestStep::PressKey { key } => {
                let action = match key.to_ascii_lowercase().as_str() {
                    "enter" | "return" => UiAction::SubmitActiveInput,
                    "backspace" => UiAction::BackspaceInput,
                    "left" | "arrowleft" => UiAction::PrevDeckCard,
                    "right" | "arrowright" => UiAction::NextDeckCard,
                    "escape" | "esc" => {
                        self.focus.focused_test_id = None;
                        UiAction::CloseOverlay
                    }
                    _ => bail!("unsupported key '{key}'"),
                };
                self.act(action);
            }
            TestStep::SetTheme { theme } => self.act(UiAction::SetTheme(*theme)),
            TestStep::SetAccent { accent } => self.act(UiAction::SetAccent(*accent)),
            TestStep::SetViewMode { mode } => {
                self.state.view_mode = *mode;
                self.mark_dirty();
            }
            TestStep::ReloadTokens => self.act(UiAction::ReloadTokens),
            TestStep::AssertNode { .. } => assert_node(&self.last_frame.ui_tree, step)?,
            TestStep::Shot { path } => self.save_shot(Path::new(path))?,
            TestStep::DumpTree => return Ok(Some(self.last_frame.ui_tree.format_indented())),
            TestStep::SetTime { .. } | TestStep::RecordFrames { .. } => {
                bail!("a running app keeps its own time; use `roger-app test script` for this step")
            }
        }
        Ok(None)
    }

    fn center_of(&self, test_id: &str) -> Result<Point> {
        let region = self
            .last_frame
            .hit_regions
            .iter()
            .rev()
            .find(|region| region.test_id.as_deref() == Some(test_id))
            .with_context(|| format!("nothing to click has the test id '{test_id}'"))?;
        let bounds = region.bounds;
        Ok(Point::new(
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        ))
    }

    fn move_pointer(&mut self, event_loop: &ActiveEventLoop, to: Point) {
        let position = PhysicalPosition::new(f64::from(to.x * self.zoom), f64::from(to.y * self.zoom));
        self.window_event(
            event_loop,
            WindowId::dummy(),
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position,
            },
        );
    }

    fn click(&mut self, event_loop: &ActiveEventLoop) {
        for state in [ElementState::Pressed, ElementState::Released] {
            self.window_event(
                event_loop,
                WindowId::dummy(),
                WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state,
                    button: MouseButton::Left,
                },
            );
        }
    }

    fn save_shot(&mut self, path: &Path) -> Result<()> {
        let offscreen = self.offscreen.as_mut().context("only a headless app takes shots")?;
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let clear = match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        };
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
        for request in [
            NativeRequest::Action(NativeAction::OpenExternal("https://example.com".into())),
            NativeRequest::Action(NativeAction::PickFiles),
            NativeRequest::Action(NativeAction::CopyText("text".into())),
            NativeRequest::ToggleQuickEntry,
            NativeRequest::SubmitQuickEntry("text".into()),
        ] {
            assert!(!is_allowed(&request), "{request:?}");
        }
        assert!(is_allowed(&NativeRequest::Close));
    }
}
