//! why: rebuilt each frame; values that change between events come from `roger_kit::Interaction`.

use crate::floating::Placement;
use crate::{Element, ElementKind};
use roger_core::{
    Anchor, Color, CursorKind, Ease, EditorBlock, EditorSpan, EditorSpanAction, Gestures,
    LayerKind, LiveMotion, MotionTarget, Point, Role, RowWindow, ScrollAxis, Secrecy, SubmitKey,
    TextStyle, UiAction,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrollSpec {
    pub axis: ScrollAxis,
    pub offset: Point,
    pub pinned: bool,
    pub pin_key: Option<String>,
    #[serde(default)]
    pub scope_key: Option<String>,
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub follow: Option<String>,
    #[serde(default)]
    pub follow_smooth: bool,
    #[serde(default)]
    pub measure_height: bool,
    #[serde(default)]
    pub on_pull: Option<UiAction>,
    pub thumb: Color,
    /// why: layout expects the children to be `[spacer, rows.., spacer]`.
    pub rows: Option<RowWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerSpec {
    pub kind: LayerKind,
    pub anchor: Option<Anchor>,
    pub placement: Placement,
    pub dismiss: Option<UiAction>,
    pub takes_focus: bool,
    pub autofocus: Option<String>,
    /// why: for tooltips and closing animations, which are drawn but must not take input.
    pub inert: bool,
}

impl LayerSpec {
    pub fn overlay() -> Self {
        Self {
            kind: LayerKind::Overlay,
            anchor: None,
            placement: Placement::default(),
            dismiss: None,
            takes_focus: false,
            autofocus: None,
            inert: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Effects {
    pub opacity: f32,
    pub dx: f32,
    pub dy: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Interact {
    pub scroll: Option<ScrollSpec>,
    pub layer: Option<LayerSpec>,
    pub gestures: Option<Gestures>,
    pub group_horizontal: Option<bool>,
    pub escape: Option<UiAction>,
    pub motions: Vec<MotionTarget>,
    pub effects: Option<Effects>,
    pub key_capture: bool,
    pub text_region: Option<String>,
    pub press_guard: Option<String>,
    #[serde(default)]
    pub live: Option<(LiveMotion, f32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorSpec {
    pub value: Option<String>,
    pub text: String,
    pub placeholder: String,
    pub style: TextStyle,
    pub placeholder_color: Color,
    pub selection_color: Color,
    pub caret_color: Color,
    pub spans: Vec<EditorSpan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmd_actions: Vec<EditorSpanAction>,
    #[serde(default)]
    pub blocks: Vec<EditorBlock>,
    #[serde(default)]
    pub supports_formatting: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slack_people: Vec<(String, String)>,
    pub spellcheck: bool,
    pub misspelled: Vec<(usize, usize)>,
    pub misspelled_color: Color,
    pub selection: (usize, usize),
    pub upstream: bool,
    pub marked: Option<(usize, usize)>,
    pub focused: bool,
    pub scroll: Point,
    pub reveal_caret: bool,
    pub multiline: bool,
    pub min_lines: usize,
    pub max_lines: usize,
    pub submit_key: SubmitKey,
    pub on_submit: Option<UiAction>,
    pub catch_all: bool,
    pub secrecy: Secrecy,
}

impl Element {
    pub fn editor(test_id: &str, spec: EditorSpec) -> Self {
        let mut el = Self::container(Role::TextBox)
            .with_test_id(test_id)
            .with_label(spec.placeholder.clone())
            .with_value(match spec.secrecy {
                Secrecy::Open => spec.text.clone(),
                Secrecy::Private => String::new(),
                Secrecy::Masked => crate::editor::dots(&spec.text),
            })
            .with_focusable(true)
            .with_focused(spec.focused)
            .with_cursor(CursorKind::Text);
        el.kind = ElementKind::Editor(Box::new(spec));
        el
    }

    pub fn interact_mut(&mut self) -> &mut Interact {
        self.interact.get_or_insert_with(Box::default)
    }

    pub fn with_layer(mut self, layer: LayerSpec) -> Self {
        self.interact_mut().layer = Some(layer);
        self
    }

    pub fn with_scroll(mut self, scroll: ScrollSpec) -> Self {
        self.style.overflow_clip = true;
        self.interact_mut().scroll = Some(scroll);
        self
    }

    fn gestures_mut(&mut self) -> &mut Gestures {
        self.interact_mut()
            .gestures
            .get_or_insert_with(Gestures::default)
    }

    pub fn on_context(mut self, action: UiAction) -> Self {
        self.gestures_mut().on_context = Some(action);
        self
    }

    pub fn on_double_click(mut self, action: UiAction) -> Self {
        self.gestures_mut().on_double_click = Some(action);
        self
    }

    pub fn on_shift_click(mut self, action: UiAction) -> Self {
        self.gestures_mut().on_shift_click = Some(action);
        self
    }

    pub fn on_cmd_click(mut self, action: UiAction) -> Self {
        self.gestures_mut().on_cmd_click = Some(action);
        self
    }

    pub fn draggable(mut self, payload: impl Into<String>) -> Self {
        self.gestures_mut().drag = Some(payload.into());
        self
    }

    pub fn accepts_drop(mut self, payload_prefix: impl Into<String>) -> Self {
        self.gestures_mut().accepts = Some(payload_prefix.into());
        self
    }

    pub fn selection_region(mut self, id: impl Into<String>) -> Self {
        self.interact_mut().text_region = Some(id.into());
        self
    }

    /// why: what is pressed here acts for the user, so it must not inherit a press meant for
    /// whatever `key` replaced.
    pub fn guard_presses(mut self, key: impl Into<String>) -> Self {
        self.interact_mut().press_guard = Some(key.into());
        self
    }

    pub fn zoom_on_wheel(mut self) -> Self {
        self.gestures_mut().zooms = true;
        self
    }

    pub fn accepts_files(mut self) -> Self {
        self.gestures_mut().accepts_files = true;
        self
    }

    pub fn with_tooltip(mut self, text: impl Into<String>) -> Self {
        self.gestures_mut().tooltip = Some(text.into());
        self
    }

    pub fn capture_keys(mut self) -> Self {
        self.interact_mut().key_capture = true;
        self
    }

    pub fn arrow_navigation(mut self, horizontal: bool) -> Self {
        self.interact_mut().group_horizontal = Some(horizontal);
        self
    }

    pub fn on_escape(mut self, action: UiAction) -> Self {
        self.interact_mut().escape = Some(action);
        self
    }

    pub fn with_motion(
        mut self,
        key: impl Into<String>,
        from: f32,
        target: f32,
        ms: u32,
        ease: Ease,
    ) -> Self {
        self.interact_mut().motions.push(MotionTarget {
            key: key.into(),
            from,
            target,
            ms,
            ease,
        });
        self
    }

    pub fn with_live(mut self, motion: LiveMotion, now: f32) -> Self {
        self.interact_mut().live = Some((motion, now));
        self
    }

    pub fn with_effects(mut self, opacity: f32, dx: f32, dy: f32) -> Self {
        self.interact_mut().effects = Some(Effects { opacity, dx, dy });
        self
    }

    pub fn measure_scroll_height(mut self) -> Self {
        if let Some(scroll) = self.interact_mut().scroll.as_mut() {
            scroll.measure_height = true;
        }
        self
    }
}
