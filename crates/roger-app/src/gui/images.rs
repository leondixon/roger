use roger_core::{Size, UiAction};
use roger_gpu::{DataUriResolver, ImageResolver, ImageStore};
use roger_shell::files::BackendFile;
use roger_state::features::shell::Loaded;
use roger_state::{AppState, BackendClient};
use std::sync::Arc;
use tokio::runtime::{Builder, Runtime};

/// Loads `data:` URIs and the files the backend serves. Anything else is refused.
struct BackendImages {
    client: BackendClient,
    runtime: Runtime,
}

impl ImageResolver for BackendImages {
    fn resolve(&self, source: &str) -> Option<Vec<u8>> {
        if source.starts_with("data:") {
            return DataUriResolver.resolve(source);
        }
        let base = self.client.base_url().parse().ok()?;
        let fetched = BackendFile::resolve(source, &base).and_then(|file| {
            self.runtime
                .block_on(file.fetch(self.client.auth_token()))
        });
        fetched
            .inspect_err(|error| tracing::warn!("failed to load an image: {error:#}"))
            .ok()
    }
}

/// Without a backend only `data:` URIs load, which the store does on its own.
pub(super) fn connect(images: &mut ImageStore, client: Option<&BackendClient>) {
    let Some(client) = client else {
        return;
    };
    match Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => images.set_resolver(Arc::new(BackendImages {
            client: client.clone(),
            runtime,
        })),
        Err(error) => tracing::error!("images from Roger will not load: {error}"),
    }
}

pub(super) fn lightbox_measurement(
    state: &AppState,
    viewport: Size,
    images: &mut ImageStore,
) -> Option<UiAction> {
    let sizes = images.sizes();
    state.lightbox_measurement(viewport, |source| Loaded {
        natural: sizes.get(source),
        failed: images.has_failed(source),
    })
}
