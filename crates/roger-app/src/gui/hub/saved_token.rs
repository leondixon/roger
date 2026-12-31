use roger_shell::hub_token::{HubTokenError, HubTokenStore};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct SavedToken {
    store: Arc<dyn HubTokenStore>,
}

impl SavedToken {
    pub(super) fn new(store: Arc<dyn HubTokenStore>) -> Self {
        Self { store }
    }

    pub(super) async fn read(&self) -> Result<Option<String>, String> {
        self.blocking(|store| {
            store
                .get()
                .inspect_err(|error| tracing::warn!(%error, "could not read the saved hub token"))
        })
        .await
    }

    pub(super) async fn save(&self, token: String) -> Result<(), String> {
        self.blocking(move |store| store.set(&token)).await
    }

    pub(super) async fn clear(&self) -> Result<(), String> {
        self.blocking(|store| store.clear()).await
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn HubTokenStore) -> Result<T, HubTokenError> + Send + 'static,
    ) -> Result<T, String> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || work(store.as_ref()))
            .await
            .map_err(|error| format!("Roger couldn't use the saved hub token: {error}"))?
            .map_err(|error| error.to_string())
    }
}
