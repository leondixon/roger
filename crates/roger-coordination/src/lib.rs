//! Multi-agent coordination domain:
//! - `auto_fix`: dev-mode error reports that start fix threads
//! - `orchestrator`: isolated event-driven Orchestrator tasks, decisions, artifacts, and event bus
//! - `sandbox`: disposable backends that mockups connect to
//! - `work`: issue-key parsing and the kept tables of the retired work board

#[cfg(test)]
extern crate self as roger_coordination;

pub mod access;
#[cfg(feature = "desktop")]
pub mod auto_fix;
pub mod events;
pub mod orchestrator;
pub mod ports;
#[cfg(feature = "desktop")]
pub mod sandbox;
pub mod state;
#[cfg(test)]
mod test_app;
pub mod work;
pub mod workspace;

pub use roger_backend_models::{llm, models, ticket_prefix};
pub use roger_db as db;
pub use roger_integrations as integrations;
pub use roger_mcp as mcp;
pub use roger_mcp::vault;
pub use roger_runtime as runtime;
pub use roger_worker as worker;

pub fn router<S: Clone + Send + Sync + 'static>(state: state::AppState) -> axum::Router<S> {
    let router = axum::Router::new()
        .merge(orchestrator::orchestrator_router());
    #[cfg(feature = "desktop")]
    let router = router
        .merge(orchestrator::tool_install_router())
        .merge(orchestrator::pair_card::router())
        .merge(orchestrator::repo_card::router())
        .merge(orchestrator::terminal_card::router())
        .merge(orchestrator::terminal_routes::router())
        .merge(auto_fix::router(&state.auto_fix))
        .merge(sandbox::router());
    router.with_state(state)
}
