use super::{ClankMode, ClankSlice, ClankSliceSpec, ClankSliceState};
use crate::db::Database;
use roger_protocol::RoutingSlot;

pub fn insert_plan(
    _db: &Database,
    _lead_task_id: &str,
    _specs: &[(ClankSliceSpec, RoutingSlot)],
) -> Result<Vec<ClankSlice>, String> {
    Err("Clank is not built yet".to_string())
}

pub fn list(_db: &Database, _lead_task_id: &str) -> Result<Vec<ClankSlice>, String> {
    Err("Clank is not built yet".to_string())
}

pub fn get_by_task(_db: &Database, _task_id: &str) -> Result<Option<ClankSlice>, String> {
    Err("Clank is not built yet".to_string())
}

pub fn save(_db: &Database, _slice: &ClankSlice) -> Result<(), String> {
    Err("Clank is not built yet".to_string())
}

pub fn move_to(
    _db: &Database,
    _lead_task_id: &str,
    _key: &str,
    _from: ClankSliceState,
    _to: ClankSliceState,
) -> Result<bool, String> {
    Err("Clank is not built yet".to_string())
}

pub fn ready(_db: &Database, _lead_task_id: &str) -> Result<Vec<ClankSlice>, String> {
    Err("Clank is not built yet".to_string())
}

pub fn set_mode(_db: &Database, _task_id: &str, _mode: ClankMode) -> Result<(), String> {
    Err("Clank is not built yet".to_string())
}
