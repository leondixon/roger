//! Multi-agent coordination domain:
//! - `auto_fix`: dev-mode error reports that start fix threads
//! - `orchestrator`: isolated event-driven Orchestrator tasks, decisions, artifacts, and event bus
//! - `sandbox`: disposable backends that mockups connect to
//! - `work`: issue-key parsing and the kept tables of the retired work board

pub mod access;
pub mod auto_fix;
pub mod orchestrator;
pub mod ports;
pub mod sandbox;
pub mod state;
pub mod work;

pub fn router<S: Clone + Send + Sync + 'static>(state: state::AppState) -> axum::Router<S> {
    axum::Router::new()
        .merge(orchestrator::pair_card::router())
        .merge(orchestrator::repo_card::router())
        .merge(orchestrator::terminal_card::router())
        .merge(orchestrator::orchestrator_router())
        .merge(auto_fix::router(&state.auto_fix))
        .merge(sandbox::router())
        .with_state(state)
}
