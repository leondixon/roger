pub mod ledger;
pub mod plan;
pub mod prompts;
pub mod schedule;

pub use super::types::{ClankMode, ClankProgress, ClankSliceState};
use roger_protocol::RoutingSlot;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_ATTEMPTS: u32 = 3;
pub const SLOT_CEILING: RoutingSlot = RoutingSlot::Medium;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClankSliceSpec {
    pub key: String,
    pub title: String,
    pub prompt: String,
    pub work_type: String,
    pub owns: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub checks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClankSlice {
    pub lead_task_id: String,
    pub key: String,
    pub position: u32,
    pub title: String,
    pub prompt: String,
    pub work_type: String,
    pub owns: Vec<String>,
    pub depends_on: Vec<String>,
    pub checks: Vec<String>,
    pub state: ClankSliceState,
    pub attempt: u32,
    pub slot: RoutingSlot,
    pub task_id: Option<String>,
    pub last_error: Option<String>,
    pub stray_files: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SplitRefusal {
    ClankOff,
    TooFewSlices,
    TooManySlices { max: usize },
    DuplicateKey { key: String },
    EmptyOwnership { slice: String },
    OverlappingOwnership { a: String, b: String, path: String },
    LeadOwnedFile { slice: String, path: String },
    UnknownDependency { slice: String, depends_on: String },
    DependencyCycle { keys: Vec<String> },
    NothingStartsInParallel,
    UnknownWorkType { slice: String, work_type: String },
    SlotTooHigh { slice: String, work_type: String, slot: RoutingSlot },
}

impl fmt::Display for SplitRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClankOff => write!(f, "Clank is off for this thread, so it may not split work into slices."),
            Self::TooFewSlices => write!(f, "A Clank plan needs at least 2 slices."),
            Self::TooManySlices { max } => write!(f, "A Clank plan may have at most {max} slices."),
            Self::DuplicateKey { key } => write!(f, "Two slices use the key '{key}'."),
            Self::EmptyOwnership { slice } => write!(f, "Slice '{slice}' owns no files."),
            Self::OverlappingOwnership { a, b, path } => write!(f, "Slices '{a}' and '{b}' both own '{path}'."),
            Self::LeadOwnedFile { slice, path } => write!(f, "Slice '{slice}' owns '{path}', a shared file the lead must change and commit first."),
            Self::UnknownDependency { slice, depends_on } => write!(f, "Slice '{slice}' depends on unknown slice '{depends_on}'."),
            Self::DependencyCycle { keys } => write!(f, "Slices depend on each other in a cycle: {}.", keys.join(" -> ")),
            Self::NothingStartsInParallel => write!(f, "Fewer than 2 slices can start at once, so this is a sequence, not a swarm."),
            Self::UnknownWorkType { slice, work_type } => write!(f, "Slice '{slice}' has unknown work type '{work_type}'."),
            Self::SlotTooHigh { slice, work_type, slot } => write!(f, "Slice '{slice}' is '{work_type}', which runs on the {} slot; Clank slices run on easy or medium. Keep that part or split it further.", slot.as_str()),
        }
    }
}
