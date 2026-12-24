use crate::http::AppState;
use tokio::task::JoinHandle;

pub fn spawn_sleeper(_state: AppState) -> JoinHandle<()> {
    tokio::spawn(async {})
}

pub async fn stop_thread_processes(_state: &AppState, _task_id: &str) {}
