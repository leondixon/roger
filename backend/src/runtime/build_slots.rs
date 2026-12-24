use crate::models::AppSettings;
use std::path::Path;

pub fn run_if_requested() -> Option<i32> {
    None
}

pub fn install(_data_dir: &Path, _settings: &AppSettings) {}

pub fn apply_settings(_settings: &AppSettings) {}

pub fn shim_dir() -> Option<&'static Path> {
    None
}
