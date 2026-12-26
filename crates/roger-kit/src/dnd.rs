//! Dragging. Every drag captures the pointer, so it keeps going outside the element and ends
//! once, with `End` or (on Escape) `Cancel`.
//!
//! ```ignore
//! // Follow the pointer: panning, resizing, sliders. Reports `UiAction::Drag(DragEvent)`.
//! canvas.with_test_id("orbit").draggable("")
//!
//! // Drag and drop: sends `UiAction::Drop { target, payload }`.
//! row.draggable(format!("task:{}", task.id))
//! let over = ctx.ui.drag.is_over("composer");
//! composer.with_test_id("composer").accepts_drop("task:").accepts_files()
//! root.children(drag_preview(ctx.ui, |payload| thread_chip(payload)))
//! ```
//!
//! Files from the OS arrive as `UiAction::DropFiles { target, paths }` and set `is_over` too. They
//! go to the target under the pointer, or else to the one around the focused field. Files pasted
//! into a field inside such a target arrive the same way.

use crate::Interaction;
use roger_core::{Anchor, LayerKind, Point};
use roger_layout::{Element, LayerSpec, Placement};
use serde::{Deserialize, Serialize};

/// Movement before a press becomes a drag, so a shaky click stays a click.
pub(crate) const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Dragging {
    pub id: String,
    pub payload: String,
    pub origin: Point,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DragState {
    pub(crate) current: Option<Dragging>,
    pub(crate) over: Option<String>,
}

impl DragState {
    pub fn is_over(&self, target: &str) -> bool {
        self.over.as_deref() == Some(target)
    }

    pub fn is_dragging(&self, source: &str) -> bool {
        self.current.as_ref().is_some_and(|d| d.id == source)
    }

    pub fn payload(&self) -> Option<&str> {
        self.current
            .as_ref()
            .map(|d| d.payload.as_str())
            .filter(|p| !p.is_empty())
    }
}

/// What follows the pointer during a drag with a payload.
pub fn drag_preview(ui: &Interaction, preview: impl FnOnce(&str) -> Element) -> Option<Element> {
    let at = ui.pointer()?;
    let payload = ui.drag.payload()?;
    Some(preview(payload).with_layer(LayerSpec {
        kind: LayerKind::Tooltip,
        anchor: Some(Anchor::Point(at)),
        placement: Placement {
            offset: 12.0,
            ..Placement::default()
        },
        dismiss: None,
        takes_focus: false,
        autofocus: None,
        inert: true,
    }))
}
