use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DockAction {
    ToggleSection(String),
    /// Hides a failed or cancelled thread from the dock. History still lists it.
    DismissEnded(String),
}
