use std::collections::BTreeMap;
use std::path::Path;

pub fn collect_worker_git_credentials(_data_dir: &Path) -> BTreeMap<String, String> {
    BTreeMap::new()
}
