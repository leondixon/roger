use anyhow::{anyhow, bail, Context, Result};
use roger_core::{
    AccentName, Color, FocusState, FrameOutput, ImeEvent, InputEvent, KeyCode, Modifiers,
    Point, PointerButton, ResolvedTokens, Size, TextMeasurer, ThemeMode,
    UiAction, UiCommand, UiTree, ViewMode,
};
use roger_gpu::{encode_png, OffscreenRenderer};
use roger_state::features::shell::{KeyContext, Loaded};
use roger_state::logic::integrations::shortcuts::KeyPress;
use roger_kit::{Clipboard, Host, Interaction, MemoryClipboard};
use roger_state::{AppState, BackendEffect};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub trait ViewRenderer {
    #[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
    fn render_frame(
        &mut self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        ui: &Interaction,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput>;
}

pub struct FnViewRenderer<F>(pub F);

impl<F> FnViewRenderer<F> {
    pub fn new(func: F) -> Self {
        Self(func)
    }
}

impl<F> ViewRenderer for FnViewRenderer<F>
where
    F: FnMut(
        &AppState,
        &ResolvedTokens,
        Size,
        ViewMode,
        f32,
        &Interaction,
        &dyn TextMeasurer,
    ) -> Result<FrameOutput>,
{
    fn render_frame(
        &mut self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        ui: &Interaction,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        (self.0)(state, tokens, viewport, mode, time_sec, ui, measurer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TestStep {
    Click {
        test_id: String,
    },
    ClickPoint {
        x: f32,
        y: f32,
    },
    DoubleClick {
        test_id: String,
    },
    RightClick {
        test_id: String,
    },
    ShiftClick {
        test_id: String,
    },
    CmdClick {
        test_id: String,
    },
    Hover {
        test_id: String,
    },
    PointerDown {
        test_id: String,
    },
    PointerUp {
        test_id: String,
    },
    PointerLeave,
    Drag {
        from: String,
        to: String,
    },
    DropFiles {
        test_id: String,
        paths: Vec<String>,
    },
    /// why: a positive `dy` moves down.
    Scroll {
        test_id: String,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
        #[serde(default)]
        cmd: bool,
    },
    TypeText {
        text: String,
    },
    /// why: a chord such as `Enter`, `cmd+a` or `shift+alt+Left`.
    PressKey {
        key: String,
    },
    ImePreedit {
        text: String,
    },
    ImeCommit {
        text: String,
    },
    Wait {
        seconds: f64,
    },
    SetTheme {
        theme: ThemeMode,
    },
    SetAccent {
        accent: AccentName,
    },
    SetViewMode {
        mode: ViewMode,
    },
    SetTime {
        seconds: f32,
    },
    RecordFrames {
        dir: String,
        prefix: String,
        count: usize,
        dt: f32,
    },
    ReplayEvents {
        events: Vec<serde_json::Value>,
        every_ms: u64,
        count: usize,
    },
    ReloadTokens,
    AssertNode {
        test_id: String,
        #[serde(default)]
        label_contains: Option<String>,
        #[serde(default)]
        value_contains: Option<String>,
        #[serde(default)]
        selected: Option<bool>,
        #[serde(default)]
        checked: Option<bool>,
    },
    AssertAbsent {
        test_id: String,
    },
    AssertFocus {
        test_id: String,
        #[serde(default)]
        selected_text: Option<String>,
    },
    Shot {
        path: String,
    },
    DumpTree {
        #[serde(default)]
        bounds: bool,
        #[serde(default)]
        path: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TestRunSummary {
    pub steps_executed: usize,
    pub assertions_passed: usize,
    pub shots_written: Vec<String>,
    pub trees: Vec<String>,
    pub final_tree: String,
    pub token_generation: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ScriptJson {
    Steps(Vec<TestStep>),
    Wrapped { steps: Vec<TestStep> },
}

/// why: other steps assert nothing, so they pass here.
pub fn assert_node(tree: &UiTree, step: &TestStep) -> Result<()> {
    let TestStep::AssertNode {
        test_id,
        label_contains,
        value_contains,
        selected,
        checked,
    } = step
    else {
        return Ok(());
    };
    let node = tree.find_by_test_id(test_id).ok_or_else(|| {
        anyhow!(
            "assert_node failed: test_id '{test_id}' not found in UI tree:\n{}",
            tree.format_indented()
        )
    })?;
    if let Some(expected) = label_contains {
        if !node.label.contains(expected) {
            bail!(
                "assert_node failed for '{test_id}': label {:?} does not contain {:?}",
                node.label,
                expected
            );
        }
    }
    if let Some(expected) = value_contains {
        let actual = node.value.as_deref().unwrap_or("");
        if !actual.contains(expected) {
            bail!(
                "assert_node failed for '{test_id}': value {:?} does not contain {:?}",
                node.value,
                expected
            );
        }
    }
    if let Some(expected) = selected {
        if node.selected != *expected {
            bail!(
                "assert_node failed for '{test_id}': expected selected={expected}, got {}",
                node.selected
            );
        }
    }
    if let Some(expected) = checked {
        if node.checked != Some(*expected) {
            bail!(
                "assert_node failed for '{test_id}': expected checked={expected:?}, got {:?}",
                node.checked
            );
        }
    }
    Ok(())
}

pub fn point_on(frame: &FrameOutput, test_id: &str) -> Result<Point> {
    let region = frame
        .hit_regions
        .iter()
        .rev()
        .find(|r| r.test_id.as_deref() == Some(test_id))
        .ok_or_else(|| anyhow!("no hit region found for test_id '{test_id}'"))?;
    let b = region.bounds;
    // why: the middle of an element may be covered by a child with its own click target.
    let spots = [
        (0.5, 0.5),
        (0.1, 0.5),
        (0.9, 0.5),
        (0.5, 0.1),
        (0.5, 0.15),
        (0.5, 0.9),
        (0.02, 0.02),
    ];
    spots
        .iter()
        .map(|(x, y)| Point::new(b.x + b.width * x, b.y + b.height * y))
        .find(|p| {
            frame
                .hit_test(*p)
                .is_some_and(|h| h.test_id.as_deref() == Some(test_id))
        })
        .ok_or_else(|| {
            let over = frame.hit_test(b.center()).and_then(|h| h.test_id.clone());
            anyhow!("'{test_id}' is covered by {over:?}")
        })
}

pub struct TestHarness<R: ViewRenderer> {
    state: AppState,
    tokens: TokenStore,
    fonts: FontEngine,
    gpu: OffscreenRenderer,
    ui: Interaction,
    clipboard: MemoryClipboard,
    ui_time: f64,
    viewport: Size,
    scale_factor: f32,
    time_sec: f32,
    renderer: R,
    effects: Vec<BackendEffect>,
}

impl<R: ViewRenderer> TestHarness<R> {
    pub fn new(state: AppState, tokens: TokenStore, renderer: R) -> Result<Self> {
        let fonts = FontEngine::new();
        let gpu = OffscreenRenderer::new().context("failed to initialize offscreen GPU renderer")?;
        let mut ui = Interaction::default();
        // why: a step's screenshot should show where an animation ends, not a frame of it.
        ui.motion.reduced = true;
        Ok(Self {
            state,
            tokens,
            fonts,
            gpu,
            ui,
            clipboard: MemoryClipboard::default(),
            ui_time: 1.0,
            viewport: Size::new(1280.0, 820.0),
            scale_factor: 2.0,
            time_sec: 1.2,
            renderer,
            effects: Vec::new(),
        })
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn take_effects(&mut self) -> Vec<BackendEffect> {
        std::mem::take(&mut self.effects)
    }

    pub fn allow_motion(&mut self) {
        self.ui.motion.reduced = false;
    }

    pub fn state_mut(&mut self) -> &mut AppState {
        &mut self.state
    }

    pub fn tokens(&self) -> &TokenStore {
        &self.tokens
    }

    pub fn focus(&self) -> &FocusState {
        &self.ui.focus
    }

    pub fn ui(&self) -> &Interaction {
        &self.ui
    }

    pub fn ui_mut(&mut self) -> &mut Interaction {
        &mut self.ui
    }

    pub fn clipboard_mut(&mut self) -> &mut MemoryClipboard {
        &mut self.clipboard
    }

    pub fn renderer(&self) -> &R {
        &self.renderer
    }

    pub fn viewport(&self) -> Size {
        self.viewport
    }

    pub fn set_viewport(&mut self, viewport: Size) {
        self.viewport = viewport;
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        self.scale_factor = scale_factor.max(0.5);
    }

    pub fn time_sec(&self) -> f32 {
        self.time_sec
    }

    pub fn set_time_sec(&mut self, time_sec: f32) {
        self.time_sec = time_sec;
    }

    fn resolve_tokens(&self) -> ResolvedTokens {
        self.tokens.resolve(self.state.theme, self.state.accent)
    }

    fn clear_color_for(&self, tokens: &ResolvedTokens) -> Color {
        match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        }
    }

    pub fn render_frame(&mut self) -> Result<FrameOutput> {
        let tokens = self.resolve_tokens();
        self.ui.advance(self.ui_time);
        let Self {
            ui,
            renderer,
            state,
            viewport,
            time_sec,
            fonts,
            ..
        } = self;
        state.set_slack_room(viewport.width, viewport.height);
        let frame = ui.settle_with_text(&tokens, &*fonts, |ui| {
            renderer.render_frame(
                state,
                &tokens,
                *viewport,
                state.view_mode,
                *time_sec,
                ui,
                fonts,
            )
        })?;
        let mut actions = self.ui.take_actions();
        if actions.is_empty() {
            actions.extend(self.measure_lightbox(&frame)?);
        }
        if actions.is_empty() {
            let focused = self.ui.focus.focused_test_id.as_deref();
            actions = self.state.terminal_sync(&frame, focused, &self.fonts);
        }
        if actions.is_empty() {
            return Ok(frame);
        }
        self.apply(actions, &frame)?;
        self.render_frame()
    }

    fn measure_lightbox(&mut self, frame: &FrameOutput) -> Result<Option<UiAction>> {
        if self.state.features.shell.lightbox.is_none() && self.state.shown_image_source().is_none()
        {
            return Ok(None);
        }
        self.gpu
            .load_images(&frame.paint_list, &self.fonts, self.viewport)?;
        let images = self.gpu.images_mut();
        let sizes = images.sizes();
        Ok(self
            .state
            .lightbox_measurement(self.viewport, |source| Loaded {
                natural: sizes.get(source),
                failed: images.has_failed(source),
            })
            .or_else(|| {
                self.state
                    .file_image_measurement(|source| sizes.get(source))
            }))
    }

    fn apply(&mut self, actions: Vec<UiAction>, frame: &FrameOutput) -> Result<()> {
        for action in actions {
            let effect = self.state.apply_action(action);
            for effect in effect.into_iter().chain(self.state.take_effects()) {
                match &effect {
                    BackendEffect::ReloadTokens => self
                        .tokens
                        .force_reload()
                        .context("failed to reload tokens after UI action")
                        .map(|_| ())?,
                    BackendEffect::Ui(command) => {
                        self.ui.command(command.clone(), frame);
                    }
                    _ => {}
                }
                self.effects.push(effect);
            }
        }
        Ok(())
    }

    /// why: has to stay the same event path the window uses.
    pub fn send(&mut self, event: InputEvent) -> Result<Option<Vec<UiAction>>> {
        let frame = self.render_frame()?;
        let clipboard = &mut self.clipboard;
        let route = self.state.terminal_route(
            &event,
            self.ui.focus.focused_test_id.as_deref(),
            self.ui.pointer(),
            self.ui_time,
            &frame,
            || clipboard.read_text(),
        );
        if let Some(route) = route.as_ref().filter(|route| !route.toolkit) {
            self.apply(route.actions.clone(), &frame)?;
            return Ok(route.handled.then(|| route.actions.clone()));
        }
        let mut response = self.ui.handle(
            &event,
            &mut Host {
                frame: &frame,
                measurer: &self.fonts,
                clipboard: &mut self.clipboard,
                now: self.ui_time,
            },
        );
        if let Some(route) = route {
            response.actions.extend(route.actions);
            response.handled |= route.handled;
        }
        self.apply(response.actions.clone(), &frame)?;
        let focus = &self.ui.focus;
        let holds = self.state.hover_actions(
            focus.hovered_test_id.as_deref(),
            focus.focused_test_id.as_deref(),
        );
        self.apply(holds, &frame)?;
        Ok(response.handled.then_some(response.actions))
    }

    pub fn dump_tree(&mut self) -> Result<String> {
        let frame = self.render_frame()?;
        Ok(frame.ui_tree.format_indented())
    }

    pub fn shot_png_bytes(&mut self) -> Result<Vec<u8>> {
        let tokens = self.resolve_tokens();
        let clear_color = self.clear_color_for(&tokens);
        let frame = self.render_frame()?;
        self.gpu
            .load_images(&frame.paint_list, &self.fonts, self.viewport)?;
        self.gpu.render_png_bytes(
            &frame.paint_list,
            &self.fonts,
            self.viewport,
            self.scale_factor,
            clear_color,
        )
    }

    pub fn shot_png(&mut self, path: impl AsRef<Path>) -> Result<(u32, u32)> {
        let tokens = self.resolve_tokens();
        let clear_color = self.clear_color_for(&tokens);
        let frame = self.render_frame()?;
        self.gpu
            .load_images(&frame.paint_list, &self.fonts, self.viewport)?;
        let (width, height, rgba) = self.gpu.render_rgba(
            &frame.paint_list,
            &self.fonts,
            self.viewport,
            self.scale_factor,
            clear_color,
        )?;
        let bytes = encode_png(width, height, &rgba)?;
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).with_context(|| {
                    format!("failed to create screenshot directory {}", parent.display())
                })?;
            }
        }
        std::fs::write(path, bytes)
            .with_context(|| format!("failed to write screenshot {}", path.display()))?;
        Ok((width, height))
    }

    fn point_on(&mut self, test_id: &str) -> Result<Point> {
        let mut frame = self.render_frame()?;
        if frame.ui_tree.find_by_test_id(test_id).is_none() {
            bail!("no node found for test_id '{test_id}'");
        }
        self.ui.command(
            UiCommand::ScrollIntoView {
                id: test_id.to_string(),
            },
            &frame,
        );
        frame = self.render_frame()?;
        point_on(&frame, test_id)
    }

    fn click_at(&mut self, point: Point) -> Result<Vec<UiAction>> {
        self.send(InputEvent::PointerMove(point))?;
        let down = self.send(InputEvent::PointerDown {
            point,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        })?;
        let up = self.send(InputEvent::PointerUp {
            point,
            button: PointerButton::Primary,
        })?;
        Ok([down, up].into_iter().flatten().flatten().collect())
    }

    pub fn click_test_id(&mut self, test_id: &str) -> Result<Option<UiAction>> {
        let point = self.point_on(test_id)?;
        self.click_point(point)
    }

    pub fn shift_click_test_id(&mut self, test_id: &str) -> Result<Option<UiAction>> {
        let point = self.point_on(test_id)?;
        self.ui_time += 1.0;
        self.send(InputEvent::PointerMove(point))?;
        let down = self.send(InputEvent::PointerDown {
            point,
            button: PointerButton::Primary,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        })?;
        let up = self.send(InputEvent::PointerUp {
            point,
            button: PointerButton::Primary,
        })?;
        Ok([down, up].into_iter().flatten().flatten().last())
    }

    pub fn cmd_click_test_id(&mut self, test_id: &str) -> Result<Option<UiAction>> {
        let point = self.point_on(test_id)?;
        self.cmd_click_point(point)
    }

    pub fn cmd_click_point(&mut self, point: Point) -> Result<Option<UiAction>> {
        self.ui_time += 1.0;
        self.send(InputEvent::PointerMove(point))?;
        let down = self.send(InputEvent::PointerDown {
            point,
            button: PointerButton::Primary,
            modifiers: Modifiers {
                cmd: true,
                ..Modifiers::default()
            },
        })?;
        let up = self.send(InputEvent::PointerUp {
            point,
            button: PointerButton::Primary,
        })?;
        Ok([down, up].into_iter().flatten().flatten().last())
    }

    pub fn click_point(&mut self, point: Point) -> Result<Option<UiAction>> {
        self.ui_time += 1.0;
        Ok(self.click_at(point)?.pop())
    }

    pub fn double_click_test_id(&mut self, test_id: &str) -> Result<()> {
        let point = self.point_on(test_id)?;
        self.ui_time += 1.0;
        self.click_at(point)?;
        self.click_at(point)?;
        Ok(())
    }

    pub fn right_click_test_id(&mut self, test_id: &str) -> Result<()> {
        let point = self.point_on(test_id)?;
        self.send(InputEvent::PointerMove(point))?;
        self.send(InputEvent::PointerDown {
            point,
            button: PointerButton::Secondary,
            modifiers: Modifiers::default(),
        })?;
        Ok(())
    }

    pub fn drag(&mut self, from: &str, to: &str) -> Result<()> {
        let start = self.point_on(from)?;
        self.ui_time += 1.0;
        self.send(InputEvent::PointerMove(start))?;
        self.send(InputEvent::PointerDown {
            point: start,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        })?;
        let end = self
            .render_frame()?
            .ui_tree
            .find_by_test_id(to)
            .ok_or_else(|| anyhow!("no node found for test_id '{to}'"))?
            .bounds
            .center();
        for t in [0.5, 1.0] {
            self.send(InputEvent::PointerMove(Point::new(
                start.x + (end.x - start.x) * t,
                start.y + (end.y - start.y) * t,
            )))?;
        }
        self.send(InputEvent::PointerUp {
            point: end,
            button: PointerButton::Primary,
        })?;
        Ok(())
    }

    pub fn scroll(&mut self, test_id: &str, delta_x: f32, delta_y: f32) -> Result<()> {
        self.scroll_with(test_id, delta_x, delta_y, Modifiers::default())
    }

    fn scroll_with(
        &mut self,
        test_id: &str,
        delta_x: f32,
        delta_y: f32,
        modifiers: Modifiers,
    ) -> Result<()> {
        let frame = self.render_frame()?;
        let node = frame
            .ui_tree
            .find_by_test_id(test_id)
            .ok_or_else(|| anyhow!("no node found for test_id '{test_id}'"))?;
        self.ui_time += 1.0;
        self.send(InputEvent::PointerMove(node.bounds.center()))?;
        self.send(InputEvent::Scroll {
            delta_x,
            delta_y,
            precise: true,
            modifiers,
        })?
        .ok_or_else(|| anyhow!("nothing scrolls at '{test_id}'"))?;
        Ok(())
    }

    pub fn hover_test_id(&mut self, test_id: &str) -> Result<()> {
        let point = self.point_on(test_id)?;
        self.send(InputEvent::PointerMove(point))?;
        Ok(())
    }

    pub fn type_text(&mut self, text: &str) -> Result<()> {
        if self.send(InputEvent::TextInput(text.to_string()))?.is_none() {
            self.state
                .apply_action(UiAction::TypeText(text.to_string()));
        }
        Ok(())
    }

    pub fn press_key(&mut self, chord: &str) -> Result<()> {
        let (key, modifiers) = parse_chord(chord)?;
        let frame = self.render_frame()?;
        let focused = self.ui.focus.focused_test_id.as_deref();
        let held = self.ui.is_settling(self.ui_time);
        if let Some(action) = shortcut_action(&self.state, &frame, focused, key, modifiers, held) {
            return self.apply(vec![action], &frame);
        }
        if self.send(InputEvent::KeyDown { key, modifiers })?.is_some()
            || modifiers != Modifiers::default()
        {
            return Ok(());
        }
        // why: mirrors what the window does with keys the toolkit leaves alone.
        let action = match key {
            KeyCode::Enter => UiAction::SubmitActiveInput,
            KeyCode::Backspace => UiAction::BackspaceInput,
            KeyCode::Escape => {
                self.ui.focus.focused_test_id = None;
                UiAction::CloseOverlay
            }
            _ => return Ok(()),
        };
        let frame = self.render_frame()?;
        self.apply(vec![action], &frame)
    }

    fn assert_focus(&mut self, test_id: &str, selected_text: Option<&str>) -> Result<()> {
        self.render_frame()?;
        let focused = self.ui.focus.focused_test_id.as_deref();
        if focused != Some(test_id) {
            bail!("assert_focus failed: expected '{test_id}', got {focused:?}");
        }
        if let Some(expected) = selected_text {
            let actual = self.ui.editors.get(test_id).map(|e| e.selected_text());
            if actual != Some(expected) {
                bail!("assert_focus failed for '{test_id}': selected {actual:?}, not {expected:?}");
            }
        }
        Ok(())
    }

    pub fn run_script(&mut self, steps: &[TestStep]) -> Result<TestRunSummary> {
        let mut steps_executed = 0usize;
        let mut assertions_passed = 0usize;
        let mut shots_written = Vec::new();
        let mut trees = Vec::new();

        for (index, step) in steps.iter().enumerate() {
            match step {
                TestStep::Click { test_id } => {
                    self.click_test_id(test_id)
                        .with_context(|| format!("step {index} (click '{test_id}') failed"))?;
                }
                TestStep::ClickPoint { x, y } => {
                    self.click_point(Point::new(*x, *y))
                        .with_context(|| format!("step {index} (click_point {x},{y}) failed"))?;
                }
                TestStep::Hover { test_id } => {
                    self.hover_test_id(test_id)
                        .with_context(|| format!("step {index} (hover '{test_id}') failed"))?;
                }
                TestStep::PointerDown { test_id } => {
                    let point = self
                        .point_on(test_id)
                        .with_context(|| format!("step {index} (pointer_down '{test_id}') failed"))?;
                    self.send(InputEvent::PointerMove(point))?;
                    self.send(InputEvent::PointerDown {
                        point,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::default(),
                    })?;
                }
                TestStep::PointerUp { test_id } => {
                    let point = self
                        .point_on(test_id)
                        .with_context(|| format!("step {index} (pointer_up '{test_id}') failed"))?;
                    self.send(InputEvent::PointerMove(point))?;
                    self.send(InputEvent::PointerUp {
                        point,
                        button: PointerButton::Primary,
                    })?;
                }
                TestStep::PointerLeave => {
                    self.send(InputEvent::PointerLeave)?;
                }
                TestStep::DoubleClick { test_id } => {
                    self.double_click_test_id(test_id)
                        .with_context(|| format!("step {index} (double_click '{test_id}') failed"))?;
                }
                TestStep::RightClick { test_id } => {
                    self.right_click_test_id(test_id)
                        .with_context(|| format!("step {index} (right_click '{test_id}') failed"))?;
                }
                TestStep::ShiftClick { test_id } => {
                    self.shift_click_test_id(test_id)
                        .with_context(|| format!("step {index} (shift_click '{test_id}') failed"))?;
                }
                TestStep::CmdClick { test_id } => {
                    self.cmd_click_test_id(test_id)
                        .with_context(|| format!("step {index} (cmd_click '{test_id}') failed"))?;
                }
                TestStep::Drag { from, to } => {
                    self.drag(from, to)
                        .with_context(|| format!("step {index} (drag '{from}' '{to}') failed"))?;
                }
                TestStep::DropFiles { test_id, paths } => {
                    let frame = self.render_frame()?;
                    let point = frame
                        .ui_tree
                        .find_by_test_id(test_id)
                        .map(|node| node.bounds.center())
                        .ok_or_else(|| {
                            anyhow!("step {index} (drop_files '{test_id}') failed: no node found")
                        })?;
                    self.send(InputEvent::FilesHover { point })?;
                    self.send(InputEvent::FilesDrop {
                        point,
                        paths: paths.clone(),
                    })?;
                }
                TestStep::Scroll {
                    test_id,
                    dx,
                    dy,
                    cmd,
                } => {
                    let modifiers = Modifiers {
                        cmd: *cmd,
                        ..Modifiers::default()
                    };
                    self.scroll_with(test_id, *dx, *dy, modifiers)
                        .with_context(|| format!("step {index} (scroll '{test_id}') failed"))?;
                }
                TestStep::ImePreedit { text } => {
                    self.send(InputEvent::Ime(ImeEvent::Preedit {
                        text: text.clone(),
                        cursor: Some((text.len(), text.len())),
                    }))?;
                }
                TestStep::ImeCommit { text } => {
                    self.send(InputEvent::Ime(ImeEvent::Commit(text.clone())))?;
                }
                TestStep::Wait { seconds } => {
                    self.ui_time += *seconds;
                }
                TestStep::TypeText { text } => {
                    self.type_text(text)
                        .with_context(|| format!("step {index} (type_text) failed"))?;
                }
                TestStep::PressKey { key } => {
                    self.press_key(key)
                        .with_context(|| format!("step {index} (press_key '{key}') failed"))?;
                }
                TestStep::SetTheme { theme } => {
                    self.state.apply_action(UiAction::SetTheme(*theme));
                }
                TestStep::SetAccent { accent } => {
                    self.state.apply_action(UiAction::SetAccent(*accent));
                }
                TestStep::SetViewMode { mode } => {
                    self.state.view_mode = *mode;
                }
                TestStep::SetTime { seconds } => {
                    self.time_sec = *seconds;
                }
                TestStep::ReplayEvents { .. } => {
                    bail!("step {index} needs a running app; use `--headless --stdin-steps`")
                }
                TestStep::RecordFrames {
                    dir,
                    prefix,
                    count,
                    dt,
                } => {
                    std::fs::create_dir_all(dir).with_context(|| {
                        format!("step {index} failed to create frame dir '{dir}'")
                    })?;
                    for frame_idx in 0..*count {
                        let out_path = Path::new(dir).join(format!("{prefix}_{frame_idx:04}.png"));
                        self.shot_png(&out_path).with_context(|| {
                            format!(
                                "step {index} (record_frames frame {frame_idx}) failed writing {}",
                                out_path.display()
                            )
                        })?;
                        shots_written.push(out_path.to_string_lossy().into_owned());
                        self.time_sec += *dt;
                    }
                }
                TestStep::ReloadTokens => {
                    self.tokens
                        .force_reload()
                        .with_context(|| format!("step {index} (reload_tokens) failed"))?;
                }
                TestStep::AssertNode { test_id, .. } => {
                    assert_node(&self.render_frame()?.ui_tree, step)
                        .with_context(|| format!("step {index} (assert_node '{test_id}') failed"))?;
                    assertions_passed += 1;
                }
                TestStep::AssertAbsent { test_id } => {
                    if self.render_frame()?.ui_tree.find_by_test_id(test_id).is_some() {
                        bail!("step {index} (assert_absent '{test_id}') failed: it is on screen");
                    }
                    assertions_passed += 1;
                }
                TestStep::AssertFocus {
                    test_id,
                    selected_text,
                } => {
                    self.assert_focus(test_id, selected_text.as_deref())
                        .with_context(|| format!("step {index} (assert_focus '{test_id}') failed"))?;
                    assertions_passed += 1;
                }
                TestStep::Shot { path } => {
                    self.shot_png(path)
                        .with_context(|| format!("step {index} (shot '{path}') failed"))?;
                    shots_written.push(path.clone());
                }
                TestStep::DumpTree { bounds, path } => {
                    let frame = self.render_frame()?;
                    let tree = if *bounds {
                        frame.ui_tree.format_indented_with_bounds()
                    } else {
                        frame.ui_tree.format_indented()
                    };
                    if let Some(path) = path {
                        std::fs::write(path, &tree)
                            .with_context(|| format!("failed to write tree to {path}"))?;
                    }
                    trees.push(tree);
                }
            }
            steps_executed += 1;
        }

        let final_tree = self.dump_tree()?;
        let token_generation = self.tokens.generation();

        Ok(TestRunSummary {
            steps_executed,
            assertions_passed,
            shots_written,
            trees,
            final_tree,
            token_generation,
        })
    }

    pub fn run_script_json(&mut self, json: &str) -> Result<TestRunSummary> {
        let payload: ScriptJson =
            serde_json::from_str(json).context("failed to parse test script JSON")?;
        let steps = match payload {
            ScriptJson::Steps(steps) | ScriptJson::Wrapped { steps } => steps,
        };
        self.run_script(&steps)
    }
}

pub fn shortcut_action(
    state: &AppState,
    frame: &FrameOutput,
    focused: Option<&str>,
    key: KeyCode,
    modifiers: Modifiers,
    held: bool,
) -> Option<UiAction> {
    let (code, text) = web_key(key);
    let press = KeyPress {
        code: &code,
        key: &text,
        meta: modifiers.cmd,
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
    };
    let context = KeyContext {
        held,
        ..KeyContext::new(frame, focused)
    };
    state.key_action(&press, context)
}

fn web_key(key: KeyCode) -> (String, String) {
    let named = |name: &str| (name.to_string(), String::new());
    match key {
        KeyCode::Left => named("ArrowLeft"),
        KeyCode::Right => named("ArrowRight"),
        KeyCode::Up => named("ArrowUp"),
        KeyCode::Down => named("ArrowDown"),
        KeyCode::Char(c) if c.is_ascii_alphabetic() => {
            (format!("Key{}", c.to_ascii_uppercase()), c.to_string())
        }
        KeyCode::Char(c) if c.is_ascii_digit() => (format!("Digit{c}"), c.to_string()),
        KeyCode::Char(c) => (String::new(), c.to_string()),
        other => named(&format!("{other:?}")),
    }
}

pub fn parse_chord(chord: &str) -> Result<(KeyCode, Modifiers)> {
    let mut parts: Vec<&str> = chord.trim().split('+').collect();
    let name = parts.pop().unwrap_or_default();
    let mut modifiers = Modifiers::default();
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "cmd" => modifiers.cmd = true,
            "mod" if cfg!(target_os = "macos") => modifiers.cmd = true,
            "mod" => modifiers.ctrl = true,
            "ctrl" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            other => bail!("unknown modifier '{other}' in '{chord}'"),
        }
    }
    let key = match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => KeyCode::Enter,
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "left" | "arrowleft" => KeyCode::Left,
        "right" | "arrowright" => KeyCode::Right,
        "up" | "arrowup" => KeyCode::Up,
        "down" | "arrowdown" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "escape" | "esc" => KeyCode::Escape,
        "tab" => KeyCode::Tab,
        "space" => KeyCode::Char(' '),
        other => match (other.chars().next(), other.chars().nth(1)) {
            (Some(c), None) => KeyCode::Char(c),
            _ => bail!("unsupported key '{name}'"),
        },
    };
    Ok((key, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        Border, CornerRadii, CursorKind, FocusStop, FrameInteraction, HitRegion, NodeId, PaintCommand, PaintList, Rect, Role,
        SemanticNode, TextStyle, UiTree,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_png_path(label: &str) -> PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "roger-test-{}-{}-{}.png",
            label,
            std::process::id(),
            seq
        ))
    }

    fn sample_renderer() -> impl ViewRenderer {
        FnViewRenderer::new(
            |state: &AppState,
             tokens: &ResolvedTokens,
             viewport: Size,
             mode: ViewMode,
             time_sec: f32,
             ui: &Interaction,
             measurer: &dyn TextMeasurer| {
                let mut paint_list = PaintList::default();
                let root_bounds = Rect::new(0.0, 0.0, viewport.width, viewport.height);

                if mode == ViewMode::Main {
                    paint_list.push(PaintCommand::Rect {
                        bounds: root_bounds,
                        radii: CornerRadii::zero(),
                        fill: tokens.bg_chat,
                        border: None,
                        shadow: None,
                    });
                }

                let btn_bounds = Rect::new(24.0, 24.0, 180.0, 36.0);
                let btn_label = if state.autonomous_mode {
                    "Autonomous: On"
                } else {
                    "Autonomous: Off"
                };
                let btn_style = TextStyle {
                    size: tokens.size_ui,
                    color: tokens.text_on_accent,
                    ..TextStyle::default()
                };
                let _ = measurer.measure(btn_label, &btn_style, Some(btn_bounds.width));
                paint_list.push(PaintCommand::Rect {
                    bounds: btn_bounds,
                    radii: CornerRadii::all(tokens.radius_md),
                    fill: if state.autonomous_mode {
                        tokens.accent_color
                    } else {
                        tokens.bg_surface
                    },
                    border: Some(Border::new(1.0, tokens.border_medium)),
                    shadow: None,
                });
                paint_list.push(PaintCommand::Text {
                    bounds: Rect::new(btn_bounds.x + 12.0, btn_bounds.y + 8.0, 156.0, 20.0),
                    text: btn_label.to_string(),
                    style: btn_style,
                });

                let input_bounds = Rect::new(24.0, 80.0, 360.0, 44.0);
                let input_focused = ui.focus.focused_test_id.as_deref() == Some("composer-input");
                paint_list.push(PaintCommand::Rect {
                    bounds: input_bounds,
                    radii: CornerRadii::all(tokens.radius_md),
                    fill: tokens.bg_composer,
                    border: Some(Border::new(
                        1.0,
                        if input_focused {
                            tokens.focus_ring
                        } else {
                            tokens.border_subtle
                        },
                    )),
                    shadow: None,
                });
                paint_list.push(PaintCommand::Text {
                    bounds: Rect::new(input_bounds.x + 12.0, input_bounds.y + 12.0, 336.0, 20.0),
                    text: if state.composer_text.is_empty() {
                        "Ask Roger...".to_string()
                    } else {
                        state.composer_text.clone()
                    },
                    style: TextStyle {
                        size: tokens.size_base,
                        color: tokens.text_primary,
                        ..TextStyle::default()
                    },
                });

                let orbit_bounds = Rect::new(420.0, 24.0, 140.0, 140.0);
                paint_list.push(PaintCommand::Orbit25 {
                    bounds: orbit_bounds,
                    time_sec,
                    active_workers: state.active_worker_count(),
                    dark_mode: tokens.theme == ThemeMode::Dark,
                    accent: tokens.accent_color,
                    scene: roger_core::OrbitSceneParams::default(),
                });

                let first_task_id = state
                    .tasks
                    .first()
                    .map(|t| t.id.clone())
                    .unwrap_or_else(|| "task-1".to_string());
                let task_bounds = Rect::new(24.0, 144.0, 360.0, 36.0);
                let task_selected = state.selected_task_id.as_deref() == Some(first_task_id.as_str());
                paint_list.push(PaintCommand::Rect {
                    bounds: task_bounds,
                    radii: CornerRadii::all(tokens.radius_sm),
                    fill: if task_selected {
                        tokens.bg_selected
                    } else {
                        tokens.bg_surface
                    },
                    border: None,
                    shadow: None,
                });

                let ui_tree = UiTree {
                    root: NodeId(1),
                    nodes: vec![
                        SemanticNode {
                            id: NodeId(1),
                            test_id: Some("app-root".to_string()),
                            role: Role::Window,
                            label: format!("Roger ({})", tokens.theme.label()),
                            value: None,
                            bounds: root_bounds,
                            focused: false,
                            selected: false,
                            disabled: false,
                            checked: None,
                            children: vec![NodeId(2), NodeId(3), NodeId(4), NodeId(5)],
                        },
                        SemanticNode {
                            id: NodeId(2),
                            test_id: Some("autonomous-btn".to_string()),
                            role: Role::Switch,
                            label: btn_label.to_string(),
                            value: None,
                            bounds: btn_bounds,
                            focused: ui.focus.focused_test_id.as_deref() == Some("autonomous-btn"),
                            selected: false,
                            disabled: false,
                            checked: Some(state.autonomous_mode),
                            children: Vec::new(),
                        },
                        SemanticNode {
                            id: NodeId(3),
                            test_id: Some("composer-input".to_string()),
                            role: Role::TextBox,
                            label: "Composer".to_string(),
                            value: Some(state.composer_text.clone()),
                            bounds: input_bounds,
                            focused: input_focused,
                            selected: false,
                            disabled: false,
                            checked: None,
                            children: Vec::new(),
                        },
                        SemanticNode {
                            id: NodeId(4),
                            test_id: Some("orbit-canvas".to_string()),
                            role: Role::Canvas,
                            label: "Orbit25".to_string(),
                            value: Some(format!("gen:{}", tokens.generation)),
                            bounds: orbit_bounds,
                            focused: false,
                            selected: false,
                            disabled: false,
                            checked: None,
                            children: Vec::new(),
                        },
                        SemanticNode {
                            id: NodeId(5),
                            test_id: Some("first-task".to_string()),
                            role: Role::ListItem,
                            label: "Primary Task".to_string(),
                            value: Some(first_task_id.clone()),
                            bounds: task_bounds,
                            focused: false,
                            selected: task_selected,
                            disabled: false,
                            checked: None,
                            children: Vec::new(),
                        },
                    ],
                };

                let hit_regions = vec![
                    HitRegion {
                        node_id: NodeId(2),
                        test_id: Some("autonomous-btn".to_string()),
                        bounds: btn_bounds,
                        action: Some(UiAction::ToggleAutonomous),
                        cmd_action: None,
                        focusable: true,
                        cursor: CursorKind::Pointer,
                    },
                    HitRegion {
                        node_id: NodeId(3),
                        test_id: Some("composer-input".to_string()),
                        bounds: input_bounds,
                        action: Some(UiAction::FocusComposer),
                        cmd_action: None,
                        focusable: true,
                        cursor: CursorKind::Text,
                    },
                    HitRegion {
                        node_id: NodeId(5),
                        test_id: Some("first-task".to_string()),
                        bounds: task_bounds,
                        action: Some(UiAction::SelectTask(first_task_id)),
                        cmd_action: None,
                        focusable: true,
                        cursor: CursorKind::Pointer,
                    },
                ];

                let stops = hit_regions
                    .iter()
                    .map(|h: &HitRegion| FocusStop {
                        id: h.test_id.clone().unwrap_or_default(),
                        node: h.node_id,
                        role: ui_tree.get(h.node_id).map_or(Role::Region, |n| n.role),
                        bounds: h.bounds,
                        clip: None,
                        radii: CornerRadii::zero(),
                        action: h.action.clone(),
                    })
                    .collect();

                Ok(FrameOutput {
                    paint_list,
                    ui_tree,
                    hit_regions,
                    interaction: FrameInteraction {
                        stops,
                        ..FrameInteraction::default()
                    },
                    ..FrameOutput::default()
                })
            },
        )
    }

    #[test]
    fn run_script_json_drives_ui_and_renders_metal_png() {
        let mut harness = TestHarness::new(
            AppState::demo(),
            TokenStore::embedded(),
            sample_renderer(),
        )
        .expect("harness init on Metal GPU");

        assert_eq!(harness.viewport(), Size::new(1280.0, 820.0));
        assert_eq!(harness.scale_factor(), 2.0);
        assert_eq!(harness.time_sec(), 1.2);

        harness.set_viewport(Size::new(600.0, 220.0));
        harness.set_scale_factor(2.0);
        harness.set_time_sec(2.4);

        let shot_path = temp_png_path("script-shot");
        let shot_str = shot_path.to_string_lossy().to_string();

        let script = serde_json::json!([
            { "op": "click", "test_id": "autonomous-btn" },
            { "op": "assert_node", "test_id": "autonomous-btn", "label_contains": "On", "checked": true },
            { "op": "hover", "test_id": "composer-input" },
            { "op": "click", "test_id": "composer-input" },
            { "op": "type_text", "text": "Build Roger GPU!" },
            { "op": "press_key", "key": "Backspace" },
            { "op": "assert_node", "test_id": "composer-input", "value_contains": "Build Roger GPU" },
            { "op": "set_theme", "theme": "Light" },
            { "op": "set_accent", "accent": "Amber" },
            { "op": "reload_tokens" },
            { "op": "assert_node", "test_id": "app-root", "label_contains": "Light" },
            { "op": "assert_node", "test_id": "orbit-canvas", "value_contains": "gen:2" },
            { "op": "dump_tree" },
            { "op": "shot", "path": shot_str },
            { "op": "press_key", "key": "Enter" },
            { "op": "click_point", "x": 60.0, "y": 40.0 },
            { "op": "assert_node", "test_id": "autonomous-btn", "checked": false },
            { "op": "press_key", "key": "Right" },
            { "op": "press_key", "key": "Left" },
            { "op": "press_key", "key": "Tab" },
            { "op": "press_key", "key": "Escape" }
        ])
        .to_string();

        let summary = harness
            .run_script_json(&script)
            .expect("run_script_json should succeed");

        assert_eq!(summary.steps_executed, 21);
        assert_eq!(summary.assertions_passed, 5);
        assert_eq!(summary.shots_written, vec![shot_path.to_string_lossy().to_string()]);
        assert_eq!(summary.trees.len(), 1);
        assert!(summary.trees[0].contains("Build Roger GPU"));
        assert!(summary.final_tree.contains("Roger (Light)"));
        assert_eq!(summary.token_generation, 2);
        assert_eq!(harness.state().theme, ThemeMode::Light);
        assert_eq!(harness.state().accent, AccentName::Amber);
        assert!(harness
            .state()
            .dispatched_messages
            .iter()
            .any(|msg| msg == "Build Roger GPU"));
        assert!(harness.state().composer_text.is_empty());
        assert_eq!(harness.focus().hovered_test_id.as_deref(), Some("autonomous-btn"));
        assert!(harness.focus().focused_test_id.is_none());

        let png_bytes = std::fs::read(&shot_path).expect("screenshot PNG must exist");
        assert!(png_bytes.len() > 200);
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

        let _ = std::fs::remove_file(&shot_path);
    }

    #[test]
    fn quick_entry_and_direct_shot_and_error_cases() {
        let mut harness = TestHarness::new(
            AppState::demo(),
            TokenStore::embedded(),
            sample_renderer(),
        )
        .expect("harness init");
        harness.set_viewport(Size::new(400.0, 200.0));
        harness.set_scale_factor(1.0);

        let wrapped = serde_json::json!({
            "steps": [
                { "op": "set_view_mode", "mode": "QuickEntry" },
                { "op": "click", "test_id": "first-task" },
                { "op": "assert_node", "test_id": "first-task", "selected": true }
            ]
        })
        .to_string();

        let summary = harness
            .run_script_json(&wrapped)
            .expect("wrapped script should pass");
        assert_eq!(summary.steps_executed, 3);
        assert_eq!(summary.assertions_passed, 1);
        assert_eq!(harness.state().view_mode, ViewMode::QuickEntry);

        let bytes = harness.shot_png_bytes().expect("shot_png_bytes");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");

        let direct_path = temp_png_path("direct-shot");
        let (w, h) = harness
            .shot_png(&direct_path)
            .expect("shot_png writes file");
        assert_eq!((w, h), (400, 200));
        let _ = std::fs::remove_file(&direct_path);

        assert!(harness.click_test_id("does-not-exist").is_err());
        assert!(harness.hover_test_id("does-not-exist").is_err());
        assert!(harness.press_key("F13").is_err());

        let bad_assert = [TestStep::AssertNode {
            test_id: "autonomous-btn".to_string(),
            label_contains: Some("Nonexistent".to_string()),
            value_contains: None,
            selected: None,
            checked: None,
        }];
        assert!(harness.run_script(&bad_assert).is_err());
    }
}
