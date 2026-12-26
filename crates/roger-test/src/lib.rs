use anyhow::{anyhow, bail, Context, Result};
use roger_core::{
    AccentName, Color, FocusState, FrameOutput, Point, ResolvedTokens, Size, TextMeasurer,
    ThemeMode, UiAction, ViewMode,
};
use roger_gpu::{encode_png, OffscreenRenderer};
use roger_state::{AppState, BackendEffect};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub trait ViewRenderer {
    #[allow(clippy::too_many_arguments)]
    fn render_frame(
        &mut self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        focus: &FocusState,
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
        &FocusState,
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
        focus: &FocusState,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        (self.0)(state, tokens, viewport, mode, time_sec, focus, measurer)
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
    Hover {
        test_id: String,
    },
    TypeText {
        text: String,
    },
    PressKey {
        key: String,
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
    Shot {
        path: String,
    },
    DumpTree,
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

pub struct TestHarness<R: ViewRenderer> {
    state: AppState,
    tokens: TokenStore,
    fonts: FontEngine,
    gpu: OffscreenRenderer,
    focus: FocusState,
    viewport: Size,
    scale_factor: f32,
    time_sec: f32,
    renderer: R,
}

impl<R: ViewRenderer> TestHarness<R> {
    pub fn new(state: AppState, tokens: TokenStore, renderer: R) -> Result<Self> {
        let fonts = FontEngine::new();
        let gpu = OffscreenRenderer::new().context("failed to initialize offscreen GPU renderer")?;
        Ok(Self {
            state,
            tokens,
            fonts,
            gpu,
            focus: FocusState::default(),
            viewport: Size::new(1280.0, 820.0),
            scale_factor: 2.0,
            time_sec: 1.2,
            renderer,
        })
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut AppState {
        &mut self.state
    }

    pub fn tokens(&self) -> &TokenStore {
        &self.tokens
    }

    pub fn focus(&self) -> &FocusState {
        &self.focus
    }

    pub fn focus_mut(&mut self) -> &mut FocusState {
        &mut self.focus
    }

    pub fn renderer(&self) -> &R {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut R {
        &mut self.renderer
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
        self.renderer.render_frame(
            &self.state,
            &tokens,
            self.viewport,
            self.state.view_mode,
            self.time_sec,
            &self.focus,
            &self.fonts,
        )
    }

    pub fn dump_tree(&mut self) -> Result<String> {
        let frame = self.render_frame()?;
        Ok(frame.ui_tree.format_indented())
    }

    pub fn shot_png_bytes(&mut self) -> Result<Vec<u8>> {
        let tokens = self.resolve_tokens();
        let clear_color = self.clear_color_for(&tokens);
        let frame = self.renderer.render_frame(
            &self.state,
            &tokens,
            self.viewport,
            self.state.view_mode,
            self.time_sec,
            &self.focus,
            &self.fonts,
        )?;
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
        let frame = self.renderer.render_frame(
            &self.state,
            &tokens,
            self.viewport,
            self.state.view_mode,
            self.time_sec,
            &self.focus,
            &self.fonts,
        )?;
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

    fn apply_hit(
        &mut self,
        focusable: bool,
        test_id: Option<String>,
        action: Option<UiAction>,
    ) -> Result<Option<UiAction>> {
        if focusable {
            self.focus.focused_test_id = test_id;
        }
        if let Some(ref act) = action {
            let effect = self.state.apply_action(act.clone());
            if matches!(effect, Some(BackendEffect::ReloadTokens)) {
                self.tokens
                    .force_reload()
                    .context("failed to reload tokens after UI action")?;
            }
        }
        Ok(action)
    }

    pub fn click_test_id(&mut self, test_id: &str) -> Result<Option<UiAction>> {
        let frame = self.render_frame()?;
        let region = frame
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.test_id.as_deref() == Some(test_id))
            .ok_or_else(|| anyhow!("no hit region found for test_id '{test_id}'"))?;
        let focusable = region.focusable;
        let region_test_id = region.test_id.clone();
        let action = region.action.clone();
        self.focus.hovered_test_id = region_test_id.clone();
        self.apply_hit(focusable, region_test_id, action)
    }

    pub fn click_point(&mut self, point: Point) -> Result<Option<UiAction>> {
        let frame = self.render_frame()?;
        let Some(region) = frame.hit_test(point) else {
            return Ok(None);
        };
        let focusable = region.focusable;
        let region_test_id = region.test_id.clone();
        let action = region.action.clone();
        self.apply_hit(focusable, region_test_id, action)
    }

    pub fn hover_test_id(&mut self, test_id: &str) -> Result<()> {
        let frame = self.render_frame()?;
        let exists = frame
            .hit_regions
            .iter()
            .any(|r| r.test_id.as_deref() == Some(test_id))
            || frame.ui_tree.find_by_test_id(test_id).is_some();
        if !exists {
            bail!("no node or hit region found for test_id '{test_id}'");
        }
        self.focus.hovered_test_id = Some(test_id.to_string());
        Ok(())
    }

    pub fn type_text(&mut self, text: &str) {
        self.state
            .apply_action(UiAction::TypeText(text.to_string()));
    }

    pub fn press_key(&mut self, key: &str) -> Result<()> {
        match key.trim().to_ascii_lowercase().as_str() {
            "enter" | "return" => {
                self.state.apply_action(UiAction::SubmitActiveInput);
                Ok(())
            }
            "backspace" => {
                self.state.apply_action(UiAction::BackspaceInput);
                Ok(())
            }
            "left" | "arrowleft" => {
                self.state.apply_action(UiAction::PrevDeckCard);
                Ok(())
            }
            "right" | "arrowright" => {
                self.state.apply_action(UiAction::NextDeckCard);
                Ok(())
            }
            "escape" | "esc" => {
                self.state.apply_action(UiAction::CloseOverlay);
                if let Some(popped) = self.focus.pop_escape() {
                    if self.focus.focused_test_id.as_deref() == Some(popped.as_str()) {
                        self.focus.focused_test_id = None;
                    }
                } else {
                    self.focus.focused_test_id = None;
                }
                Ok(())
            }
            "tab" => {
                let frame = self.render_frame()?;
                let mut focusable_ids: Vec<String> = Vec::new();
                for region in &frame.hit_regions {
                    if !region.focusable {
                        continue;
                    }
                    if let Some(id) = &region.test_id {
                        if !focusable_ids.iter().any(|existing| existing == id) {
                            focusable_ids.push(id.clone());
                        }
                    }
                }
                if !focusable_ids.is_empty() {
                    let next_idx = self
                        .focus
                        .focused_test_id
                        .as_deref()
                        .and_then(|cur| focusable_ids.iter().position(|id| id == cur))
                        .map_or(0, |idx| (idx + 1) % focusable_ids.len());
                    self.focus.focused_test_id = Some(focusable_ids[next_idx].clone());
                }
                Ok(())
            }
            other => bail!("unsupported key '{other}'"),
        }
    }

    fn assert_node(
        &mut self,
        test_id: &str,
        label_contains: Option<&str>,
        value_contains: Option<&str>,
        selected: Option<bool>,
        checked: Option<bool>,
    ) -> Result<()> {
        let frame = self.render_frame()?;
        let node = frame.ui_tree.find_by_test_id(test_id).ok_or_else(|| {
            anyhow!(
                "assert_node failed: test_id '{test_id}' not found in UI tree:\n{}",
                frame.ui_tree.format_indented()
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
            if node.selected != expected {
                bail!(
                    "assert_node failed for '{test_id}': expected selected={expected}, got {}",
                    node.selected
                );
            }
        }
        if let Some(expected) = checked {
            if node.checked != Some(expected) {
                bail!(
                    "assert_node failed for '{test_id}': expected checked={expected:?}, got {:?}",
                    node.checked
                );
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
                TestStep::TypeText { text } => {
                    self.type_text(text);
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
                TestStep::AssertNode {
                    test_id,
                    label_contains,
                    value_contains,
                    selected,
                    checked,
                } => {
                    self.assert_node(
                        test_id,
                        label_contains.as_deref(),
                        value_contains.as_deref(),
                        *selected,
                        *checked,
                    )
                    .with_context(|| format!("step {index} (assert_node '{test_id}') failed"))?;
                    assertions_passed += 1;
                }
                TestStep::Shot { path } => {
                    self.shot_png(path)
                        .with_context(|| format!("step {index} (shot '{path}') failed"))?;
                    shots_written.push(path.clone());
                }
                TestStep::DumpTree => {
                    let tree = self
                        .dump_tree()
                        .with_context(|| format!("step {index} (dump_tree) failed"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        Border, CornerRadii, CursorKind, HitRegion, NodeId, PaintCommand, PaintList, Rect, Role,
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
             focus: &FocusState,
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
                let input_focused = focus.focused_test_id.as_deref() == Some("composer-input");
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
                            focused: focus.focused_test_id.as_deref() == Some("autonomous-btn"),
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
                        focusable: true,
                        cursor: CursorKind::Pointer,
                    },
                    HitRegion {
                        node_id: NodeId(3),
                        test_id: Some("composer-input".to_string()),
                        bounds: input_bounds,
                        action: Some(UiAction::FocusComposer),
                        focusable: true,
                        cursor: CursorKind::Text,
                    },
                    HitRegion {
                        node_id: NodeId(5),
                        test_id: Some("first-task".to_string()),
                        bounds: task_bounds,
                        action: Some(UiAction::SelectTask(first_task_id)),
                        focusable: true,
                        cursor: CursorKind::Pointer,
                    },
                ];

                Ok(FrameOutput {
                    paint_list,
                    ui_tree,
                    hit_regions,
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
        assert_eq!(harness.focus().hovered_test_id.as_deref(), Some("composer-input"));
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
