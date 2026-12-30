use serde::{Deserialize, Serialize};

pub const EVERY_MACHINE: &str = "every";

pub fn is_every_machine(node_id: &str) -> bool {
    node_id.trim().eq_ignore_ascii_case(EVERY_MACHINE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MachineRunPhase {
    #[default]
    Confirming,
    Started,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct MachineRun {
    #[serde(default)]
    pub phase: MachineRunPhase,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub machines: Vec<MachineRunTarget>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct MachineRunTarget {
    pub node_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub not_run: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct StartMachineRunBody {
    pub node_ids: Vec<String>,
}
