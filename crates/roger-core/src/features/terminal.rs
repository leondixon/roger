use crate::{KeyCode, Modifiers, Point, Size};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TerminalAction {
    Key {
        id: String,
        key: KeyCode,
        modifiers: Modifiers,
    },
    Text {
        id: String,
        text: String,
    },
    Paste {
        id: String,
        text: String,
    },
    Copy(String),
    SelectAll(String),
    PointerDown {
        id: String,
        at: Point,
        time: f64,
        modifiers: Modifiers,
    },
    PointerDrag {
        id: String,
        at: Point,
        modifiers: Modifiers,
    },
    PointerUp {
        id: String,
        at: Point,
        modifiers: Modifiers,
    },
    PointerMove {
        id: String,
        at: Point,
        modifiers: Modifiers,
    },
    PointerLeave(String),
    Wheel {
        id: String,
        dy: f32,
        at: Point,
    },
    Layout {
        id: String,
        cell: Size,
        view: Size,
        focused: bool,
    },
    Reload(String),
    Hidden(String),
}
