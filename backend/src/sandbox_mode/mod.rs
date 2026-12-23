//! why: what a backend does differently when it runs *as* a disposable sandbox (`ROGER_SANDBOX=1`)
//! is kept apart from the live backend's side in `coordination::sandbox`, which starts and stops them.

mod agent;
mod guard;
mod seed;
mod stand_ins;

pub use agent::{agents, model_override, pin_cheap_models, MISSING_ADAPTER_COMMAND};
pub use guard::{check_data_dir, force_exit_soon, launcher_gone};
pub use seed::{seed, SEEDED_FILE};
pub use stand_ins::integration_urls;

use crate::http::AppState;
use axum::Router;

pub fn enabled() -> bool {
    std::env::var("ROGER_SANDBOX").as_deref() == Ok("1")
}

/// Linear and Slack stand-ins under `/sandbox/linear` and `/sandbox/slack/{method}`. Empty
/// outside sandbox mode.
pub fn stand_in_router() -> Router<AppState> {
    if enabled() {
        stand_ins::router()
    } else {
        Router::new()
    }
}
