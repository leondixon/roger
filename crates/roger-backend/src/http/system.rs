use crate::app::{AppState, ServerState};
use crate::models::ComputeSnapshot;
use axum::{extract::State, routing::get, Json, Router};

pub fn router() -> Router<ServerState> {
    Router::new().route("/api/system/compute", get(get_compute))
}

async fn get_compute(State(state): State<AppState>) -> Json<ComputeSnapshot> {
    let settings = state.db.get_settings().unwrap_or_default();
    let active_tasks = state.orchestrator.active_task_count();
    let queued_tasks =
        crate::coordination::orchestrator::store::count_compute_queued_tasks(&state.db);
    let auto_paused_tasks =
        crate::coordination::orchestrator::store::count_compute_paused_tasks(&state.db);
    Json(
        state
            .compute
            .latest_snapshot(&settings, active_tasks, queued_tasks, auto_paused_tasks),
    )
}
