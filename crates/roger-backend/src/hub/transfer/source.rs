use super::wire::RepoRef;
use crate::app::AppState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const NOT_BUILT: &str = "Not built yet.";

pub struct CopySpec<'a> {
    pub source_machine: &'a str,
    pub source_name: &'a str,
    pub hub_machine: &'a str,
    pub mini_node: &'a str,
    pub handed: &'a [String],
}

/// why: titles of threads with a turn running on any worker.
pub async fn busy_worker_threads(_state: &AppState) -> Result<Vec<String>, String> {
    Err(NOT_BUILT.into())
}

/// why: ids of unfinished threads of this Mac whose files are on a worker other than `mini_node`.
pub fn handover_threads(_state: &AppState, _mini_node: &str) -> Result<Vec<String>, String> {
    Err(NOT_BUILT.into())
}

/// why: titles of unfinished threads whose files are on `node_id`.
pub fn unfinished_threads_on(_state: &AppState, _node_id: &str) -> Result<Vec<String>, String> {
    Err(NOT_BUILT.into())
}

pub fn pause(_state: &AppState) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

pub fn restore_settings(
    _state: &AppState,
    _autopilot: bool,
    _queue_paused: bool,
) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

pub fn data_size(_state: &AppState) -> Result<u64, String> {
    Err(NOT_BUILT.into())
}

pub fn backup(_state: &AppState, _dest: &Path) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

/// why: returns the files written, relative to `out`.
pub fn safe_copy(
    _state: &AppState,
    _out: &Path,
    _spec: &CopySpec<'_>,
) -> Result<Vec<PathBuf>, String> {
    Err(NOT_BUILT.into())
}

pub fn export_keys(
    _state: &AppState,
    _mini_node: &str,
) -> Result<BTreeMap<String, String>, String> {
    Err(NOT_BUILT.into())
}

pub fn repos(_state: &AppState) -> Result<Vec<RepoRef>, String> {
    Err(NOT_BUILT.into())
}

pub async fn switch_workers_off(_state: &AppState, _ids: &[String]) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

pub async fn switch_workers_on(_state: &AppState, _ids: &[String]) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

pub fn hand_over(_state: &AppState, _ids: &[String], _hub_machine: &str) -> Result<(), String> {
    Err(NOT_BUILT.into())
}

pub fn take_back(_state: &AppState, _ids: &[String]) -> Result<(), String> {
    Err(NOT_BUILT.into())
}
