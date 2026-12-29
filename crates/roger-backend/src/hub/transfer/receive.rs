use super::host::HubHost;
use axum::Router;
use std::sync::Arc;

pub struct Receiver {
    host: Arc<dyn HubHost>,
}

impl Receiver {
    pub fn new(host: Arc<dyn HubHost>) -> Arc<Self> {
        Arc::new(Self { host })
    }

    pub fn host(&self) -> &Arc<dyn HubHost> {
        &self.host
    }
}

/// why: carries no auth of its own; the caller puts it behind the worker token.
pub fn router(_receiver: Arc<Receiver>) -> Router {
    Router::new()
}
