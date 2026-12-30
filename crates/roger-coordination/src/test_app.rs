use crate::access::PreviewSigner;
use crate::state::AppState;
use axum::{Extension, Router};
use std::sync::Arc;

pub fn build_router(state: AppState) -> Router {
    crate::router(state)
}

pub fn build_app(state: AppState, auth_token: Arc<String>) -> Router {
    build_router(state).layer(Extension(PreviewSigner(auth_token)))
}
