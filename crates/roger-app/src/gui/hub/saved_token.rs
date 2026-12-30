use roger_shell::hub_token::HubTokenStore;
use roger_shell::legacy_keychain::LegacyHubToken;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Import {
    NotAsked,
    Pending,
    Failed(String),
    Settled,
}

/// why: the import and every change share one lock, so a slow Keychain prompt can't undo them.
#[derive(Clone)]
pub(super) struct SavedToken {
    store: Arc<dyn HubTokenStore>,
    legacy: Option<Arc<dyn LegacyHubToken>>,
    import: Arc<Mutex<Import>>,
}

impl SavedToken {
    pub(super) fn new(
        store: Arc<dyn HubTokenStore>,
        legacy: Option<Arc<dyn LegacyHubToken>>,
    ) -> Self {
        Self {
            store,
            legacy,
            import: Arc::new(Mutex::new(Import::NotAsked)),
        }
    }

    /// why: the next read does the import, so nothing can read before it has finished.
    pub(super) fn ask_for_import(&self) {
        let mut import = self.import();
        if *import == Import::NotAsked {
            *import = Import::Pending;
        }
    }

    pub(super) async fn read(&self) -> Result<Option<String>, String> {
        self.blocking(Self::read_now).await
    }

    pub(super) async fn save(&self, token: String) -> Result<(), String> {
        self.blocking(move |saved| {
            let mut import = saved.import();
            saved.store.set(&token).map_err(|error| error.to_string())?;
            *import = Import::Settled;
            Ok(())
        })
        .await
    }

    pub(super) async fn clear(&self) -> Result<(), String> {
        self.blocking(|saved| {
            let mut import = saved.import();
            *import = Import::Settled;
            saved.delete_legacy();
            saved.store.clear().map_err(|error| error.to_string())
        })
        .await
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let saved = self.clone();
        tokio::task::spawn_blocking(move || work(&saved))
            .await
            .map_err(|error| format!("Roger couldn't use the saved hub token: {error}"))?
    }

    fn import(&self) -> MutexGuard<'_, Import> {
        self.import.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read_now(&self) -> Result<Option<String>, String> {
        let mut import = self.import();
        if *import == Import::Pending {
            *import = match self.run_import() {
                Ok(()) => Import::Settled,
                Err(reason) => {
                    let message = format!(
                        "Roger couldn't move the hub token out of the Keychain ({reason}). \
                         Paste the hub token or pair again."
                    );
                    tracing::warn!("{message}");
                    Import::Failed(message)
                }
            };
        }
        match (self.store.get(), &*import) {
            (Ok(None), Import::Failed(message)) => Err(message.clone()),
            (Ok(token), _) => Ok(token),
            (Err(error), _) => {
                tracing::warn!(%error, "could not read the saved hub token");
                Err(error.to_string())
            }
        }
    }

    fn run_import(&self) -> Result<(), String> {
        let Some(legacy) = &self.legacy else {
            return Ok(());
        };
        match self.store.get() {
            // why: an earlier import stopped before it removed the old item.
            Ok(Some(_)) => self.delete_legacy(),
            // why: the read that follows reports it, and the old item stays for a later start.
            Err(_) => {}
            Ok(None) => {
                let old = legacy.read().map_err(|error| error.to_string())?;
                let Some(token) = old.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
                    return Ok(());
                };
                self.store.set(token).map_err(|error| error.to_string())?;
                if !matches!(self.store.get(), Ok(Some(ref saved)) if saved == token) {
                    self.store.clear().map_err(|error| error.to_string())?;
                    return Err("the saved copy didn't read back".to_string());
                }
                self.delete_legacy();
            }
        }
        Ok(())
    }

    fn delete_legacy(&self) {
        if let Some(Err(error)) = self.legacy.as_ref().map(|legacy| legacy.delete()) {
            tracing::warn!(%error, "could not remove the old hub token from the Keychain");
        }
    }
}
