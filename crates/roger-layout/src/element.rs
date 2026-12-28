use crate::interact::{EditorSpec, Interact};
use crate::style::{Dim, LayoutStyle};
use roger_core::{
    Border, Color, CornerRadii, CursorKind, IconKind, NativeAction, ObjectFit, OrbitSceneParams,
    PaintCommand, PixelSpriteKind, RichText, Role, Selectable, Shadow, Size, TextSpan, TextStyle,
    Transform, UiAction, WebContent,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ElementKind {
    Box,
    Text {
        text: String,
        style: TextStyle,
    },
    Icon {
        icon: IconKind,
        color: Color,
        size: f32,
        #[serde(default)]
        rotation: f32,
    },
    PixelArt {
        sprite: PixelSpriteKind,
        size: f32,
    },
    RadialGlow {
        center_x_frac: f32,
        center_y_frac: f32,
        radius_x: f32,
        radius_y: f32,
        color: Color,
    },
    Orbit25 {
        time_sec: f32,
        active_workers: u32,
        dark_mode: bool,
        accent: Color,
        #[serde(default)]
        scene: OrbitSceneParams,
    },
    Editor(Box<EditorSpec>),
    /// why: children sit beneath the page, so they serve as its loading or fallback content.
    Web {
        id: String,
        content: WebContent,
        zoom: f32,
    },
    RichText {
        text: Arc<RichText>,
        select: Option<Arc<Selectable>>,
    },
    Image {
        source: String,
        natural: Size,
        fit: ObjectFit,
    },
    Drawing {
        commands: Arc<Vec<PaintCommand>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextTracking {
    #[default]
    Inherit,
    Body,
    Normal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub test_id: Option<String>,
    pub role: Role,
    pub label: String,
    pub value: Option<String>,
    pub style: LayoutStyle,
    pub background: Option<Color>,
    pub border: Option<Border>,
    pub radii: CornerRadii,
    pub shadow: Option<Shadow>,
    pub action: Option<UiAction>,
    pub focusable: bool,
    pub focused: bool,
    pub selected: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub cursor: CursorKind,
    #[serde(default)]
    pub transform: Option<Transform>,
    #[serde(default)]
    pub tracking: TextTracking,
    pub kind: ElementKind,
    pub children: Vec<Element>,
    #[serde(default)]
    pub interact: Option<Box<Interact>>,
}

impl Element {
    pub fn container(role: Role) -> Self {
        Self {
            test_id: None,
            role,
            label: String::new(),
            value: None,
            style: LayoutStyle::default(),
            background: None,
            border: None,
            radii: CornerRadii::zero(),
            shadow: None,
            action: None,
            focusable: false,
            focused: false,
            selected: false,
            disabled: false,
            checked: None,
            cursor: CursorKind::Default,
            transform: None,
            tracking: TextTracking::Inherit,
            kind: ElementKind::Box,
            children: Vec::new(),
            interact: None,
        }
    }

    pub fn row(role: Role) -> Self {
        Self::container(role).with_style(LayoutStyle::row())
    }

    pub fn column(role: Role) -> Self {
        Self::container(role).with_style(LayoutStyle::column())
    }

    pub fn text(text: impl Into<String>, style: TextStyle) -> Self {
        let text = text.into();
        let mut el = Self::container(Role::Text);
        el.label = text.clone();
        el.kind = ElementKind::Text { text, style };
        el
    }

    pub fn ellipsis(mut self) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.wrap = false;
                self.style.ellipsis = true;
                if matches!(self.style.min_width, Dim::Auto) {
                    self.style.min_width = Dim::Px(0.0);
                }
                if matches!(self.style.max_width, Dim::Auto) {
                    self.style.max_width = Dim::Percent(100.0);
                }
                self.style.flex_shrink = 1.0;
            }
            ElementKind::RichText { text, .. } => {
                Arc::make_mut(text).wrap = false;
                self.style.ellipsis = true;
                if matches!(self.style.min_width, Dim::Auto) {
                    self.style.min_width = Dim::Px(0.0);
                }
                if matches!(self.style.max_width, Dim::Auto) {
                    self.style.max_width = Dim::Percent(100.0);
                }
                self.style.flex_shrink = 1.0;
            }
            _ => {}
        }
        self
    }

    pub fn max_lines(mut self, max_lines: usize) -> Self {
        let limit = max_lines.max(1);
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.wrap = limit > 1;
                self.style.max_lines = Some(limit);
                self.style.ellipsis = true;
                if matches!(self.style.min_width, Dim::Auto) {
                    self.style.min_width = Dim::Px(0.0);
                }
                if matches!(self.style.max_width, Dim::Auto) {
                    self.style.max_width = Dim::Percent(100.0);
                }
                self.style.flex_shrink = 1.0;
            }
            ElementKind::RichText { text, .. } => {
                Arc::make_mut(text).wrap = limit > 1;
                self.style.max_lines = Some(limit);
                self.style.ellipsis = true;
                if matches!(self.style.min_width, Dim::Auto) {
                    self.style.min_width = Dim::Px(0.0);
                }
                if matches!(self.style.max_width, Dim::Auto) {
                    self.style.max_width = Dim::Percent(100.0);
                }
                self.style.flex_shrink = 1.0;
            }
            _ => {}
        }
        self
    }

    pub fn rich_text(text: RichText) -> Self {
        let mut el = Self::container(Role::Text);
        el.label = text.plain_text();
        el.kind = ElementKind::RichText {
            text: Arc::new(text),
            select: None,
        };
        el
    }

    pub fn image(source: impl Into<String>, natural: Size, fit: ObjectFit) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Image {
            source: source.into(),
            natural,
            fit,
        };
        el
    }

    /// why: commands take no part in layout, so give the element a size.
    pub fn drawing(commands: Vec<PaintCommand>) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Drawing {
            commands: Arc::new(commands),
        };
        el
    }

    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.transform = Some(transform);
        self
    }

    pub fn with_selectable(mut self, selectable: Selectable) -> Self {
        match &mut self.kind {
            ElementKind::RichText { select, .. } => {
                *select = Some(Arc::new(selectable));
                self.cursor = CursorKind::Text;
            }
            ElementKind::Text { text, style } => {
                let rich = RichText::new(style, vec![TextSpan::new(text.as_str(), style)]);
                self.kind = ElementKind::RichText {
                    text: Arc::new(rich),
                    select: Some(Arc::new(selectable)),
                };
                self.cursor = CursorKind::Text;
            }
            _ => {}
        }
        self
    }

    pub fn icon(icon: IconKind, color: Color, size: f32) -> Self {
        let mut el = Self::container(Role::Region);
        el.style.flex_shrink = 0.0;
        el.kind = ElementKind::Icon {
            icon,
            color,
            size,
            rotation: 0.0,
        };
        el
    }

    pub fn with_rotation(mut self, rotation: f32) -> Self {
        if let ElementKind::Icon {
            rotation: current, ..
        } = &mut self.kind
        {
            *current = rotation;
        }
        self
    }

    pub fn pixel_art(sprite: PixelSpriteKind, size: f32) -> Self {
        let mut el = Self::container(Role::Region);
        el.style.flex_shrink = 0.0;
        el.kind = ElementKind::PixelArt { sprite, size };
        el
    }

    pub fn radial_glow(
        center_x_frac: f32,
        center_y_frac: f32,
        radius_x: f32,
        radius_y: f32,
        color: Color,
    ) -> Self {
        let mut el = Self::container(Role::Region);
        el.kind = ElementKind::RadialGlow {
            center_x_frac,
            center_y_frac,
            radius_x,
            radius_y,
            color,
        };
        el
    }

    pub fn orbit25(time_sec: f32, active_workers: u32, dark_mode: bool, accent: Color) -> Self {
        Self::orbit25_with_scene(
            time_sec,
            active_workers,
            dark_mode,
            accent,
            OrbitSceneParams::default(),
        )
    }

    pub fn orbit25_with_scene(
        time_sec: f32,
        active_workers: u32,
        dark_mode: bool,
        accent: Color,
        scene: OrbitSceneParams,
    ) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Orbit25 {
            time_sec,
            active_workers,
            dark_mode,
            accent,
            scene,
        };
        el
    }

    pub fn web(id: impl Into<String>, content: WebContent) -> Self {
        let id = id.into();
        let mut el = Self::container(Role::WebPage)
            .with_test_id(id.clone())
            .with_focusable(true)
            .with_action(UiAction::Native(NativeAction::EnterPage {
                surface_id: id.clone(),
            }));
        el.kind = ElementKind::Web {
            id,
            content,
            zoom: 1.0,
        };
        el
    }

    pub fn with_web_zoom(mut self, zoom: f32) -> Self {
        if let ElementKind::Web { zoom: target, .. } = &mut self.kind {
            *target = zoom;
        }
        self
    }

    pub fn with_test_id(mut self, test_id: impl Into<String>) -> Self {
        self.test_id = Some(test_id.into());
        self
    }

    pub fn with_role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_style(mut self, mut style: LayoutStyle) -> Self {
        if self.style.ellipsis {
            style.ellipsis = true;
            if matches!(style.min_width, Dim::Auto) {
                style.min_width = Dim::Px(0.0);
            }
            if matches!(style.max_width, Dim::Auto) {
                style.max_width = Dim::Percent(100.0);
            }
        }
        if let Some(max_lines) = self.style.max_lines {
            style.max_lines = Some(max_lines);
        }
        self.style = style;
        self
    }

    pub fn with_background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    pub fn with_border(mut self, border: Border) -> Self {
        self.border = Some(border);
        self
    }

    pub fn with_radii(mut self, radii: CornerRadii) -> Self {
        self.radii = radii;
        self
    }

    pub fn with_radius(mut self, radius: f32) -> Self {
        self.radii = CornerRadii::all(radius);
        self
    }

    pub fn with_shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    pub fn with_action(mut self, action: UiAction) -> Self {
        self.action = Some(action);
        if self.cursor == CursorKind::Default {
            self.cursor = CursorKind::Pointer;
        }
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn with_checked(mut self, checked: Option<bool>) -> Self {
        self.checked = checked;
        self
    }

    pub fn with_cursor(mut self, cursor: CursorKind) -> Self {
        self.cursor = cursor;
        self
    }

    pub fn with_normal_tracking(mut self) -> Self {
        self.tracking = TextTracking::Normal;
        self
    }

    pub fn with_body_tracking(mut self) -> Self {
        self.tracking = TextTracking::Body;
        self
    }

    pub fn with_letter_spacing(mut self, px: f32) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.font = style.font.tracked(px);
            }
            ElementKind::Editor(spec) => {
                spec.style.font = spec.style.font.tracked(px);
            }
            ElementKind::RichText { text, .. } => {
                for span in &mut Arc::make_mut(text).spans {
                    span.font = span.font.tracked(px);
                }
            }
            _ => {}
        }
        self
    }

    pub fn with_letter_spacing_em(mut self, em: f32) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.font = style.font.tracked(style.size * em);
            }
            ElementKind::Editor(spec) => {
                spec.style.font = spec.style.font.tracked(spec.style.size * em);
            }
            ElementKind::RichText { text, .. } => {
                for span in &mut Arc::make_mut(text).spans {
                    span.font = span.font.tracked(span.size * em);
                }
            }
            _ => {}
        }
        self
    }

    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children);
        self
    }
}

pub(crate) fn is_layer(element: &Element) -> bool {
    element
        .interact
        .as_ref()
        .is_some_and(|i| i.layer.is_some())
}
