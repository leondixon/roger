use super::{ClankSlice, ClankSliceSpec};
use crate::orchestrator::types::OrchTask;
use crate::state::AppState;

pub async fn submit(
    _state: &AppState,
    _lead: &OrchTask,
    _specs: Vec<ClankSliceSpec>,
) -> Result<Vec<ClankSlice>, String> {
    Err("Clank is not built yet".to_string())
}

pub async fn on_slice_finished(_state: &AppState, _slice_task: &OrchTask) -> Result<(), String> {
    Err("Clank is not built yet".to_string())
}
