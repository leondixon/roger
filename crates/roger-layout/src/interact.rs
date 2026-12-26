//! What an [`Element`] declares about interaction. Everything here is rebuilt each frame;
//! values that change between events (offsets, selection) are passed in from
//! `roger_kit::Interaction`. Views normally use the `roger_kit` helpers, which fill these in.

use crate::floating::Placement;
use crate::{Element, ElementKind};
use roger_core::{
    Anchor, Color, CursorKind, Ease, Gestures, LayerKind, MotionTarget, Point, Role, RowWindow,
    ScrollAxis, Secrecy, SubmitKey, EditorSpan, TextStyle, UiAction,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrollSpec {
    pub axis: ScrollAxis,
    pub offset: Point,
    /// Ignore `offset` and show the end.
    pub pinned: bool,
    /// Pins again whenever this value changes, such as the id of the newest sent message.
    pub pin_key: Option<String>,
    pub thumb: Color,
    /// Set when the children are `[spacer, rows.., spacer]`; layout fills in the heights.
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
    /// Drawn but ignored by pointer and keyboard, for tooltips and closing animations.
    pub inert: bool,
}

impl LayerSpec {
    /// Drawn over everything, modals included, without taking focus.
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
    /// Fixed end and moving end, as byte offsets into `text`.
    pub selection: (usize, usize),
    /// At a soft wrap, show the caret at the end of the upper line.
    pub upstream: bool,
    /// Range of `text` still being composed by the input method.
    pub marked: Option<(usize, usize)>,
    pub focused: bool,
    pub scroll: Point,
    /// Adjust `scroll` so the caret is visible.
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

    /// Arrow keys move between the focusable children.
    pub fn arrow_navigation(mut self, horizontal: bool) -> Self {
        self.interact_mut().group_horizontal = Some(horizontal);
        self
    }

    /// Escape runs `action` while this element is on screen and nothing above it wants the key.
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

    /// Fades and shifts the element and its children without affecting layout around it.
    pub fn with_effects(mut self, opacity: f32, dx: f32, dy: f32) -> Self {
        self.interact_mut().effects = Some(Effects { opacity, dx, dy });
        self
    }
}
