//! why: a drag captures the pointer, so it carries on outside the element and ends exactly once.

use crate::Interaction;
use roger_core::{Anchor, LayerKind, Point};
use roger_layout::{Element, LayerSpec, Placement};
use serde::{Deserialize, Serialize};

/// why: without a threshold a shaky click would become a drag.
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
