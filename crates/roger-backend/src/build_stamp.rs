use crate::worker::self_update::{install_build_stamp, BuildStamp};

fn text(value: Option<&'static str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn number(value: Option<&'static str>) -> Option<i64> {
    value.and_then(|s| s.trim().parse().ok())
}

fn flag(value: Option<&'static str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// why: build.rs stamps only this crate, so `option_env!` anywhere below it reads nothing.
pub fn install() {
    install_build_stamp(BuildStamp {
        commit: text(option_env!("ROGER_GIT_COMMIT")),
        profile: text(option_env!("ROGER_BUILD_PROFILE")),
        commit_epoch: number(option_env!("ROGER_GIT_COMMIT_EPOCH")),
        built_at_epoch: number(option_env!("ROGER_BUILD_EPOCH")),
        git_dirty: flag(option_env!("ROGER_GIT_DIRTY")),
        inputs: include_str!("../build-inputs.txt"),
    });
}
