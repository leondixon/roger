pub(crate) use crate::http::build_router;
pub(crate) use crate::server::build_app;

pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
