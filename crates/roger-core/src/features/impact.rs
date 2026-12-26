use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ImpactAction {
    Select(Option<String>),
    Submodule(Option<String>),
    Zoom(Option<u16>),
    Focus,
}
