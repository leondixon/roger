//! In-memory Linear and Slack, holding only the calls Roger really sends. A sandbox has no route
//! to the real services, and these start fresh with every sandbox.

mod linear;
mod slack;
#[cfg(test)]
mod tests;

use axum::routing::{any, post};
use axum::Router;

/// Placeholder credentials, saved so the UI shows both services as connected.
pub const LINEAR_API_KEY: &str = "lin_api_sandbox";
pub const SLACK_USER_TOKEN: &str = "xoxp-sandbox";

const NOT_AVAILABLE: &str = "not available in the sandbox";

#[derive(Clone)]
pub struct StandIns {
    linear: linear::Workspace,
    slack: slack::Workspace,
}

impl StandIns {
    pub fn seeded() -> Self {
        Self {
            linear: linear::Workspace::seeded(),
            slack: slack::Workspace::seeded(),
        }
    }

    pub fn reset(&self) {
        self.linear.reset();
        self.slack.reset();
    }

    pub fn router<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        Router::new()
            .merge(
                Router::new()
                    .route("/sandbox/linear", post(linear::handle))
                    .with_state(self.linear.clone()),
            )
            .merge(
                Router::new()
                    .route("/sandbox/slack/{method}", any(slack::handle))
                    .with_state(self.slack.clone()),
            )
    }
}

#[cfg(test)]
pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    StandIns::seeded().router()
}

/// Where `ExternalIntegrations` sends its calls when this process is a sandbox.
pub fn integration_urls() -> Option<(String, String)> {
    if !super::enabled() {
        return None;
    }
    // With no port the URL is unusable, which beats falling back to the real services.
    let port = std::env::var("ROGER_PORT").unwrap_or_default();
    let base = format!("http://127.0.0.1:{port}/sandbox");
    Some((format!("{base}/linear"), format!("{base}/slack")))
}
