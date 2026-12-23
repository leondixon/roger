//! Multi-agent coordination domain:
//! - `auto_fix`: dev-mode error reports that start fix threads
//! - `orchestrator`: isolated event-driven Orchestrator tasks, decisions, artifacts, and event bus
//! - `sandbox`: disposable backends that mockups connect to
//! - `work`: issue-key parsing and the kept tables of the retired work board

pub mod auto_fix;
pub mod orchestrator;
pub mod sandbox;
pub mod work;
